//! Direct-AST Lens & In-Place Surgical Mutator for the canonical `mix { }` block (`SPEC.md` §10, `ML.11`).

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use crate::{
    ast::{MixProp, MixRow, MixSend},
    lens::TonaDocumentLens,
    types::SourceLocation,
};

/// Canonical mix block keywords and unit constants.
pub const KW_MIX: &str = "mix";
pub const KW_MASTER: &str = "master";
pub const KW_MUTE: &str = "mute";
pub const KW_PAN: &str = "pan";
pub const KW_COLOR: &str = "color";
pub const UNIT_DB: &str = "db";
pub const DEFAULT_GAIN_DB: f64 = 0.0;
pub const MIN_COLUMN_WIDTH: usize = 8;
pub const COLUMN_SPACING: usize = 2;

/// Strongly-typed mutation specification for a channel strip row in `mix { }`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackMixMutation {
    /// Optional fader gain level in dB.
    pub volume_db: Option<f64>,
    /// Optional stereo pan position (-1.0 to 1.0).
    pub pan: Option<f64>,
    /// Optional channel mute flag.
    pub muted: Option<bool>,
    /// Optional return bus sends: `(bus_name, gain_db)` pairs.
    pub sends: Vec<(String, f64)>,
    /// Optional visual channel color tag (e.g. `"amber"` or `"#amber"`).
    pub color: Option<String>,
}

impl TrackMixMutation {
    #[must_use]
    pub fn volume(db: f64) -> Self {
        Self {
            volume_db: Some(db),
            ..Default::default()
        }
    }

    #[must_use]
    pub fn pan(p: f64) -> Self {
        Self {
            pan: Some(p),
            ..Default::default()
        }
    }

    #[must_use]
    pub fn mute(m: bool) -> Self {
        Self {
            muted: Some(m),
            ..Default::default()
        }
    }

    #[must_use]
    pub fn send(bus: impl Into<String>, level_db: f64) -> Self {
        Self {
            sends: vec![(bus.into(), level_db)],
            ..Default::default()
        }
    }

    #[must_use]
    pub fn color(c: impl Into<String>) -> Self {
        Self {
            color: Some(c.into()),
            ..Default::default()
        }
    }
}

/// Silent fader floor (dB) representing `-inf dB` in canonical `mix { }` syntax.
pub const SILENT_FADER_FLOOR_DB: f64 = -120.0;

/// Formats a floating-point gain value as a canonical `db` string.
#[must_use]
pub fn format_gain_db(g: f64) -> String {
    if g.is_nan() {
        return String::from("0db");
    }
    if g <= SILENT_FADER_FLOOR_DB {
        return String::from("-120db");
    }
    let clamped = g.min(24.0);
    let rounded = (clamped * 10.0).round() / 10.0;
    if (rounded - rounded.round()).abs() < 1e-4 {
        format!("{}db", rounded.round() as i64)
    } else {
        format!("{rounded:.1}db")
    }
}

/// Formats a floating-point pan value (-1.0 to 1.0) without unnecessary trailing zeros.
#[must_use]
pub fn format_clean_pan(p: f64) -> String {
    let s = format!("{p:.2}");
    if s.ends_with('0') && s.contains('.') {
        let trimmed = s.trim_end_matches('0');
        if trimmed.ends_with('.') {
            format!("{trimmed}0")
        } else {
            trimmed.to_string()
        }
    } else {
        s
    }
}

fn try_parse_mix_ast(source: &str) -> Option<crate::types::ast::Program> {
    match crate::parse_script(source) {
        Ok(prog) => Some(prog),
        Err(diags) => {
            tracing::debug!(
                error_count = diags.len(),
                "Mix lens AST parse fell back to scanner"
            );
            None
        }
    }
}

/// Locates the byte span `(start_byte, end_byte)` of the `mix { ... }` block in `source`.
#[must_use]
pub fn find_mix_block_span(source: &str) -> Option<(usize, usize)> {
    let parsed = try_parse_mix_ast(source);
    find_mix_block_span_with_ast(source, parsed.as_ref())
}

/// Locates the byte span `(start_byte, end_byte)` of the `mix { ... }` block using an optional pre-parsed AST.
#[must_use]
pub fn find_mix_block_span_with_ast(
    source: &str,
    ast: Option<&crate::types::ast::Program>,
) -> Option<(usize, usize)> {
    if let Some(prog) = ast {
        let mb = prog.body.iter().find_map(|s| match s {
            crate::types::ast::Statement::Mix(b) => Some(b),
            _ => None,
        })?;
        if let Some(span) = mb.span {
            return Some(span);
        }
    }

    // Fallback scanner: locate keyword "mix" at statement start followed only by whitespace before '{'
    let mut search_from = 0;
    while let Some(rel_p) = source[search_from..].find(KW_MIX) {
        let p = search_from + rel_p;
        let line_start = source[..p].rfind('\n').map_or(0, |idx| idx + 1);
        let prefix_on_line = &source[line_start..p];
        let at_stmt_start = prefix_on_line.bytes().all(|b| b.is_ascii_whitespace())
            || prefix_on_line.trim_end().ends_with(';');
        let after_p = p + KW_MIX.len();
        let after_ok = after_p < source.len()
            && (source.as_bytes()[after_p].is_ascii_whitespace()
                || source.as_bytes()[after_p] == b'{');

        if at_stmt_start
            && after_ok
            && let Some(b) = source[after_p..].find('{')
            && source[after_p..after_p + b]
                .bytes()
                .all(|ch| ch.is_ascii_whitespace())
        {
            let brace_pos = after_p + b;
            let mut depth = 0;
            for (i, c) in source[brace_pos..].char_indices() {
                if c == '{' {
                    depth += 1;
                } else if c == '}' {
                    depth -= 1;
                    if depth == 0 {
                        return Some((p, brace_pos + i + 1));
                    }
                }
            }
        }
        search_from = p + KW_MIX.len();
    }
    None
}

fn is_pure_fx_or_visual_module(module_type: &str) -> bool {
    let clean = module_type.trim();
    if matches!(
        clean,
        "Chorus"
            | "Reverb"
            | "Delay"
            | "PingPongDelay"
            | "GrainDelay"
            | "MultitapDelay"
            | "TapeEffect"
            | "Compressor"
            | "Limiter"
            | "Eq"
            | "HighPass"
            | "LowPass"
            | "LadderFilter"
            | "ZdfFilter"
            | "Distortion"
            | "Saturator"
            | "Overdrive"
            | "Bitcrusher"
            | "Phaser"
            | "Flanger"
            | "AutoPan"
            | "StereoImager"
            | "StereoWidener"
            | "MonoMaker"
            | "MasterBus"
            | "PitchLock"
            | "VideoOut"
            | "OscOut"
            | "MidiOut"
            | "MidiOutput"
            | "CvOut"
            | "DmxOut"
            | "ShmOut"
            | "ShmSink"
            | "NetDsp"
            | "Lfo"
            | "Envelope"
            | "Adsr"
            | "EnvelopeFollower"
            | "Visualizer"
            | "LufsMeter"
            | "Tuning"
            | "Groove"
            | "AudioIn"
    ) {
        return true;
    }
    let canonical = crate::audio_engine_bridge::resolve_canonical_module(clean);
    crate::evaluator::routing_graph::is_non_audio_sink_module(&canonical)
}

#[must_use]
fn root_constructor_callee(expr: &crate::types::Expression) -> Option<&str> {
    use crate::types::Expression;
    match expr {
        Expression::FunctionCall { callee, .. } => Some(callee.as_str()),
        Expression::MethodCall { object, .. } => root_constructor_callee(object),
        Expression::ParamLock { target, .. } => root_constructor_callee(target),
        _ => None,
    }
}

#[must_use]
fn is_audio_track_or_bus_ctor(callee: &str, custom_ctors: &[String]) -> bool {
    if is_pure_fx_or_visual_module(callee) {
        return false;
    }
    if custom_ctors
        .iter()
        .any(|name| name.eq_ignore_ascii_case(callee))
    {
        return true;
    }
    if crate::evaluator::declarations_and_pipes::is_polysynth_archetype_callee(
        &callee.to_ascii_lowercase(),
    ) || crate::audio_engine_bridge::is_bus_constructor(callee)
    {
        return true;
    }
    let canonical = crate::audio_engine_bridge::resolve_canonical_module(callee);
    if is_pure_fx_or_visual_module(&canonical) {
        return false;
    }
    if matches!(
        canonical.as_str(),
        "Mixer"
            | "Looper"
            | "LiveLooper"
            | "AudioClip"
            | "DrumRack"
            | "Vst3"
            | "Clap"
            | "SandboxedVst3"
    ) {
        return true;
    }
    crate::evaluator::routing_graph::is_generator_module(&canonical)
}

/// Extracts active track and bus identifiers declared across `source` and `lens`.
#[must_use]
pub fn extract_active_track_idents(source: &str, lens: Option<&TonaDocumentLens>) -> Vec<String> {
    let mut idents = Vec::new();
    let mut skipped_idents: Vec<String> = Vec::new();

    if let Some(doc_lens) = lens {
        for inst in &doc_lens.instruments {
            if is_pure_fx_or_visual_module(&inst.module_type) {
                skipped_idents.push(inst.instrument_id.clone());
                continue;
            }
            if !idents.contains(&inst.instrument_id) {
                idents.push(inst.instrument_id.clone());
            }
        }
        for pat in &doc_lens.drum_patterns {
            if !skipped_idents
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&pat.instrument_id))
                && !idents.contains(&pat.instrument_id)
            {
                idents.push(pat.instrument_id.clone());
            }
        }
        for seq in &doc_lens.melodic_sequences {
            if !skipped_idents
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&seq.instrument_id))
                && !idents.contains(&seq.instrument_id)
            {
                idents.push(seq.instrument_id.clone());
            }
        }
    }

    // Secondary top-level AST scan (never descends into `fn`, `#section`, `song`, or `mix` blocks,
    // and only admits real audio track/bus constructors).
    if let Some(prog) = try_parse_mix_ast(source) {
        use crate::types::Statement;
        let custom_ctors: Vec<String> = prog
            .body
            .iter()
            .filter_map(|stmt| match stmt {
                Statement::SynthDef { name, .. } | Statement::PresetDef { name, .. } => {
                    Some(name.clone())
                }
                _ => None,
            })
            .collect();
        for stmt in &prog.body {
            let (ident, ctor_opt) = match stmt {
                Statement::Declaration {
                    kind,
                    name,
                    module_type,
                    init,
                    ..
                } if !kind.eq_ignore_ascii_case("let") && !kind.eq_ignore_ascii_case("const") => {
                    let ctor = module_type
                        .as_deref()
                        .or_else(|| init.as_ref().and_then(root_constructor_callee));
                    (name.as_str(), ctor)
                }
                Statement::Assignment {
                    target: crate::types::Expression::Identifier { name, .. },
                    value,
                    ..
                } => (name.as_str(), root_constructor_callee(value)),
                _ => continue,
            };
            let Some(ctor) = ctor_opt else {
                continue;
            };
            if !is_audio_track_or_bus_ctor(ctor, &custom_ctors) {
                if !skipped_idents.iter().any(|s| s.eq_ignore_ascii_case(ident)) {
                    skipped_idents.push(ident.to_string());
                }
                continue;
            }
            if !ident.is_empty()
                && !ident.eq_ignore_ascii_case(KW_MASTER)
                && !skipped_idents.iter().any(|s| s.eq_ignore_ascii_case(ident))
                && !idents.iter().any(|e| e.eq_ignore_ascii_case(ident))
            {
                idents.push(ident.to_string());
            }
        }
    }

    idents.retain(|id| !skipped_idents.iter().any(|s| s.eq_ignore_ascii_case(id)));
    idents
}

#[derive(Default)]
pub(crate) struct TopLevelScanState {
    brace_depth: usize,
    paren_depth: usize,
    bracket_depth: usize,
    triple_quote: Option<u8>,
    quote_char: Option<u8>,
}

impl TopLevelScanState {
    #[must_use]
    pub(crate) const fn is_top_level(&self) -> bool {
        self.brace_depth == 0
            && self.paren_depth == 0
            && self.bracket_depth == 0
            && self.triple_quote.is_none()
            && self.quote_char.is_none()
    }

    pub(crate) const fn advance_line(&mut self, line: &str) {
        let bytes = line.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if let Some(tq) = self.triple_quote {
                if i + 2 < bytes.len() && bytes[i] == tq && bytes[i + 1] == tq && bytes[i + 2] == tq
                {
                    self.triple_quote = None;
                    i += 3;
                    continue;
                }
                i += 1;
                continue;
            }
            if let Some(q) = self.quote_char {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == q {
                    self.quote_char = None;
                }
                i += 1;
                continue;
            }
            if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
                break;
            }
            if i + 2 < bytes.len()
                && matches!(bytes[i], b'"' | b'\'')
                && bytes[i + 1] == bytes[i]
                && bytes[i + 2] == bytes[i]
            {
                self.triple_quote = Some(bytes[i]);
                i += 3;
                continue;
            }
            match bytes[i] {
                b'"' | b'\'' => self.quote_char = Some(bytes[i]),
                b'{' => self.brace_depth += 1,
                b'}' => self.brace_depth = self.brace_depth.saturating_sub(1),
                b'(' => self.paren_depth += 1,
                b')' => self.paren_depth = self.paren_depth.saturating_sub(1),
                b'[' => self.bracket_depth += 1,
                b']' => self.bracket_depth = self.bracket_depth.saturating_sub(1),
                _ => {}
            }
            i += 1;
        }
    }

    /// Returns `true` when a top-level line starts a `Routing` statement (Group 7) or a later
    /// canonical block (`mix`, `#section`, `song`, `live`) that must appear after track/bus
    /// declarations (Group 6, `SPEC.md` §18).
    #[must_use]
    pub(crate) fn is_top_level_routing_or_block_line(line: &str, include_section_kw: bool) -> bool {
        let (code_raw, _) = crate::formatter::split_code_and_comment(line.trim());
        let t = code_raw.trim();
        if t.is_empty() {
            return false;
        }
        if t.starts_with("mix ")
            || t.starts_with("mix{")
            || t.starts_with('#')
            || (include_section_kw && (t.starts_with("section ") || t.starts_with("sec ")))
            || t.starts_with("song ")
            || t.starts_with("song{")
            || t.starts_with("live ")
            || t.starts_with("live{")
        {
            return true;
        }
        !t.contains('=')
            && (t.contains(".duck(")
                || t.contains(".send(")
                || crate::formatter::scan::has_top_level_routing_arrow(t))
    }

    #[must_use]
    pub(crate) fn find_top_level_decl_insert_line(
        lines: &[String],
        include_section_kw: bool,
    ) -> usize {
        let mut scan = Self::default();
        for (idx, line) in lines.iter().enumerate() {
            if scan.is_top_level()
                && Self::is_top_level_routing_or_block_line(line, include_section_kw)
            {
                return idx;
            }
            scan.advance_line(line);
        }
        lines.len()
    }
}

/// Finds the byte offset of the first top-level `#section`, `section`, `song {`, or `live {`
/// block so `mix { }` is inserted before arrangement/sections per `SPEC.md`.
#[must_use]
fn find_mix_canonical_insertion_offset(source: &str) -> Option<usize> {
    let mut scan = TopLevelScanState::default();
    let mut offset = 0usize;
    for raw_line in source.split_inclusive('\n') {
        let trimmed = raw_line.trim_start();
        if scan.is_top_level()
            && (trimmed.starts_with('#')
                || trimmed.starts_with("section ")
                || trimmed.starts_with("song ")
                || trimmed.starts_with("song{")
                || trimmed.starts_with("live ")
                || trimmed.starts_with("live{"))
        {
            return Some(offset);
        }
        scan.advance_line(raw_line);
        offset += raw_line.len();
    }
    None
}

/// Materializes a default `mix { ... }` block containing rows for active tracks and master,
/// inserted before `#section` / `song { }` per `SPEC.md` canonical ordering.
#[must_use]
pub fn materialize_default_mix_block(source: &str, lens: &TonaDocumentLens) -> String {
    if find_mix_block_span(source).is_some() {
        return source.to_string();
    }

    let active_tracks = extract_active_track_idents(source, Some(lens));
    let mut rows = Vec::new();

    for track in active_tracks {
        if track.eq_ignore_ascii_case(KW_MASTER) {
            continue;
        }
        rows.push(MixRow {
            target: track,
            gain_db: Some(DEFAULT_GAIN_DB),
            gain_span: None,
            props: Vec::new(),
            loc: SourceLocation::default(),
            span: None,
        });
    }

    rows.push(MixRow {
        target: KW_MASTER.to_string(),
        gain_db: Some(DEFAULT_GAIN_DB),
        gain_span: None,
        props: Vec::new(),
        loc: SourceLocation::default(),
        span: None,
    });

    let mix_block_text = format_mix_block_rows(&rows);
    if source.trim().is_empty() {
        return format!("{mix_block_text}\n");
    }
    if let Some(insert_at) = find_mix_canonical_insertion_offset(source) {
        let before = source[..insert_at].trim_end();
        let after = &source[insert_at..];
        if before.is_empty() {
            format!("{mix_block_text}\n\n{after}")
        } else {
            format!("{before}\n\n{mix_block_text}\n\n{after}")
        }
    } else {
        let trimmed = source.trim_end();
        format!("{trimmed}\n\n{mix_block_text}\n")
    }
}

/// Aligns columns cleanly for a slice of [`MixRow`]s following `SPEC.md` §10 and `ML.11`.
#[must_use]
pub fn align_mix_rows(rows: &[MixRow]) -> Vec<String> {
    let max_target_len = rows.iter().map(|r| r.target.len()).max().unwrap_or(4);
    let max_gain_len = rows
        .iter()
        .filter_map(|r| r.gain_db.map(|g| format_gain_db(g).len()))
        .fold(0usize, usize::max);

    let target_w = (max_target_len + COLUMN_SPACING).max(MIN_COLUMN_WIDTH);
    let gain_w = (max_gain_len + 1).max(MIN_COLUMN_WIDTH);

    let mut formatted_rows = Vec::new();
    for r in rows {
        let mut props = Vec::new();
        if let Some(p) = r.pan() {
            props.push(format!("{KW_PAN}: {}", format_clean_pan(p)));
        }
        for send in r.sends() {
            props.push(format!("{}: {}", send.bus, format_gain_db(send.gain_db)));
        }
        if r.is_muted() {
            props.push(KW_MUTE.to_string());
        }
        if let Some(c) = r.color() {
            let tag = c.trim_start_matches('#');
            props.push(format!("{KW_COLOR}: #{tag}"));
        }

        let gain_str = r.gain_db.map_or(String::new(), format_gain_db);
        formatted_rows.push((r.target.clone(), gain_str, props));
    }

    let max_props_count = formatted_rows
        .iter()
        .map(|(_, _, props)| props.len())
        .fold(0usize, usize::max);

    let mut max_prop_w = vec![0usize; max_props_count];
    for col in 0..max_props_count {
        let max_w = formatted_rows
            .iter()
            .filter_map(|(_, _, props)| {
                if props.len() > col + 1 {
                    Some(props[col].len())
                } else {
                    None
                }
            })
            .fold(0usize, usize::max);
        max_prop_w[col] = if max_w > 0 { max_w + COLUMN_SPACING } else { 0 };
    }

    let mut out = Vec::new();
    for (target, gain, props) in formatted_rows {
        let line = if props.is_empty() {
            if gain.is_empty() {
                format!("    {target}")
            } else {
                format!("    {target:<target_w$}{gain}")
            }
        } else {
            let mut props_part = String::new();
            for (idx, prop) in props.iter().enumerate() {
                if idx < props.len() - 1 && max_prop_w[idx] > 0 {
                    let pad = max_prop_w[idx]
                        .saturating_sub(prop.len())
                        .max(COLUMN_SPACING);
                    props_part.push_str(prop);
                    for _ in 0..pad {
                        props_part.push(' ');
                    }
                } else if idx < props.len() - 1 {
                    props_part.push_str(prop);
                    props_part.push_str("  ");
                } else {
                    props_part.push_str(prop);
                }
            }

            if gain.is_empty() {
                format!("    {target:<target_w$}{props_part}")
            } else {
                format!("    {target:<target_w$}{gain:<gain_w$}{props_part}")
            }
        };
        out.push(line);
    }
    out
}

/// Serializes rows inside `mix { }` into a formatted block string with aligned columns.
#[must_use]
pub fn format_mix_block_rows(rows: &[MixRow]) -> String {
    let lines = align_mix_rows(rows);
    format!(
        r#"mix {{
{}
}}"#,
        lines.join("\n")
    )
}

/// Parses existing [`MixRow`]s from a `mix { }` snippet.
///
/// # Errors
/// Returns an error if the snippet cannot be parsed or contains no mix block.
pub fn parse_mix_rows_from_snippet(snippet: &str) -> Result<Vec<MixRow>, String> {
    let res = crate::parse_script(snippet)
        .map_err(|e| format!("Failed to parse mix block snippet: {e}"))?;
    for stmt in res.body {
        if let crate::types::ast::Statement::Mix(mb) = stmt {
            return Ok(mb.rows);
        }
    }
    Err(String::from("No mix block found in parsed snippet"))
}

/// Extracts [`MixRow`]s and byte span from `source`.
#[must_use]
pub fn get_mix_block_rows(source: &str) -> Option<(Vec<MixRow>, (usize, usize))> {
    let parsed = try_parse_mix_ast(source);
    get_mix_block_rows_with_ast(source, parsed.as_ref())
}

/// Extracts [`MixRow`]s and byte span from `source` using an optional pre-parsed AST.
#[must_use]
pub fn get_mix_block_rows_with_ast(
    source: &str,
    ast: Option<&crate::types::ast::Program>,
) -> Option<(Vec<MixRow>, (usize, usize))> {
    let span = find_mix_block_span_with_ast(source, ast)?;
    if let Some(prog) = ast {
        for stmt in &prog.body {
            if let crate::types::ast::Statement::Mix(mb) = stmt {
                return Some((mb.rows.clone(), span));
            }
        }
    }
    let snippet = &source[span.0..span.1];
    match parse_mix_rows_from_snippet(snippet) {
        Ok(rows) => Some((rows, span)),
        Err(err) => {
            tracing::debug!(error = %err, "Failed parsing fallback mix block snippet");
            None
        }
    }
}

fn apply_mutation_to_row(row: &mut MixRow, mutation: &TrackMixMutation) {
    if let Some(v) = mutation.volume_db {
        row.gain_db = Some(v);
    }
    if let Some(p) = mutation.pan {
        row.props.retain(|pr| !matches!(pr, MixProp::Pan { .. }));
        row.props.push(MixProp::Pan {
            value: p,
            span: None,
        });
    }
    if let Some(m) = mutation.muted {
        row.props.retain(|pr| !matches!(pr, MixProp::Mute { .. }));
        if m {
            row.props.push(MixProp::Mute { span: None });
        }
    }
    for (bus, gain_db) in &mutation.sends {
        row.props.retain(|pr| match pr {
            MixProp::Send(s) => !s.bus.eq_ignore_ascii_case(bus),
            _ => true,
        });
        row.props.push(MixProp::Send(MixSend {
            bus: bus.clone(),
            gain_db: *gain_db,
            span: None,
        }));
    }
    if let Some(ref c) = mutation.color {
        row.props.retain(|pr| !matches!(pr, MixProp::Color { .. }));
        let tag = c.trim_start_matches('#').to_string();
        row.props.push(MixProp::Color { tag, span: None });
    }
}

/// Mutates or inserts a track's channel strip row inside `mix { }` in place.
///
/// If `mix { }` does not yet exist in `source`, materializes a default `mix { }` block
/// before applying the mutation.
///
/// # Errors
/// Returns an error message if parsing fails.
pub fn update_mix_row(
    source: &str,
    track_id: &str,
    mutation: &TrackMixMutation,
) -> Result<String, String> {
    let mut working_source = String::from(source);
    if find_mix_block_span(&working_source).is_none() {
        let lens = crate::lens::extract_document_lens(&working_source);
        working_source = materialize_default_mix_block(&working_source, &lens);
    }

    let (mut rows, (mix_start, mix_end)) = get_mix_block_rows(&working_source)
        .ok_or_else(|| String::from("Failed to locate or parse mix { } block in source"))?;

    let target_clean = track_id.trim();
    if let Some(existing_row) = rows
        .iter_mut()
        .find(|r| r.target.eq_ignore_ascii_case(target_clean))
    {
        apply_mutation_to_row(existing_row, mutation);
    } else {
        let mut new_row = MixRow {
            target: target_clean.to_string(),
            gain_db: None,
            gain_span: None,
            props: Vec::new(),
            loc: SourceLocation::default(),
            span: None,
        };
        apply_mutation_to_row(&mut new_row, mutation);

        if let Some(pos) = rows.iter().position(|r| r.is_master()) {
            rows.insert(pos, new_row);
        } else {
            rows.push(new_row);
        }
    }

    let new_mix_block_text = format_mix_block_rows(&rows);
    working_source.replace_range(mix_start..mix_end, &new_mix_block_text);
    Ok(working_source)
}

/// Materializes a default `mix { }` block if absent and updates the track row in place.
///
/// # Errors
/// Returns an error message if mutation fails.
pub fn materialize_and_update_mix(
    source: &str,
    track_id: &str,
    mutation: &TrackMixMutation,
    lens: &TonaDocumentLens,
) -> Result<String, String> {
    let mut working_source = String::from(source);
    if find_mix_block_span(&working_source).is_none() {
        working_source = materialize_default_mix_block(&working_source, lens);
    }
    update_mix_row(&working_source, track_id, mutation)
}

/// Extended per-track mixer routing & polarity settings extracted from `.tona` (`M39.5`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackMixExtensions {
    /// Declared `Bus(...)` receiving this track's audio (`None` = direct to `master`).
    pub output_bus: Option<String>,
    /// Per-track stereo width (`0.0..=2.0`, `None` when default `1.0` / omitted).
    pub stereo_width: Option<f64>,
    /// Whether track polarity (`Ø`) is inverted.
    pub phase_inverted: bool,
    /// Return bus identifiers whose send taps pre-fader (e.g. `["send_1"]`).
    pub pre_fader_sends: Vec<String>,
}

const MIX_META_PREFIX: &str = "// @mix ";

fn is_valid_ident_token(s: &str) -> bool {
    let trimmed = s.trim();
    !trimmed.is_empty()
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !trimmed.as_bytes()[0].is_ascii_digit()
}

fn find_bus_decl_in_line(line: &str) -> Option<(String, usize, usize, Vec<String>)> {
    let trimmed = line.trim();
    if trimmed.starts_with("//") {
        return None;
    }
    let body = trimmed
        .strip_prefix("let ")
        .map_or(trimmed, str::trim_start);
    let (lhs, rhs) = body.split_once('=')?;
    if rhs.starts_with('=') {
        return None;
    }
    let bus_name = lhs.trim();
    if !is_valid_ident_token(bus_name) {
        return None;
    }
    let rhs_trimmed = rhs.trim_start();
    let after_bus = rhs_trimmed.strip_prefix("Bus(")?;
    let close_rel = after_bus.find(')')?;
    let inside = &after_bus[..close_rel];
    let members: Vec<String> = inside
        .split(',')
        .map(str::trim)
        .filter(|m| is_valid_ident_token(m))
        .map(String::from)
        .collect();
    let open_in_line = line.find("Bus(")? + 4;
    let close_in_line = open_in_line + close_rel;
    Some((bus_name.to_string(), open_in_line, close_in_line, members))
}

/// Lists all canonical `<bus> = Bus(member1, member2, ...)` declarations in `source`.
#[must_use]
pub fn list_declared_buses_in_source(source: &str) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for line in source.lines() {
        if let Some((bus_name, _, _, members)) = find_bus_decl_in_line(line) {
            out.push((bus_name, members));
        }
    }
    out
}

/// Routes `track_id` into canonical `<bus> = Bus(...)` or back to `master` when `target_bus` is `None`.
///
/// # Errors
/// Returns an error if `track_id` or a requested `target_bus` is not a valid identifier.
pub fn route_track_to_bus_in_source(
    source: &str,
    track_id: &str,
    target_bus: Option<&str>,
) -> Result<String, String> {
    let clean_track = track_id.trim();
    if !is_valid_ident_token(clean_track) {
        return Err(format!("Invalid track identifier '{track_id}'"));
    }
    let target_clean = target_bus.map(str::trim).filter(|b| {
        !b.is_empty()
            && !b.eq_ignore_ascii_case("master")
            && !b.eq_ignore_ascii_case("out")
            && !b.eq_ignore_ascii_case("master1_2")
            && !b.eq_ignore_ascii_case("master 1/2")
    });
    if let Some(bus_name) = target_clean
        && !is_valid_ident_token(bus_name)
    {
        return Err(format!("Invalid bus identifier '{bus_name}'"));
    }

    let mut target_bus_found = false;
    let mut out_lines: Vec<String> = Vec::new();
    for line in source.lines() {
        if let Some((bus_name, open_col, close_col, mut members)) = find_bus_decl_in_line(line) {
            members.retain(|m| !m.eq_ignore_ascii_case(clean_track));
            if let Some(tgt) = target_clean
                && bus_name.eq_ignore_ascii_case(tgt)
            {
                members.push(String::from(clean_track));
                target_bus_found = true;
            }
            let mut updated_line = String::with_capacity(line.len() + clean_track.len() + 4);
            updated_line.push_str(&line[..open_col]);
            updated_line.push_str(&members.join(", "));
            updated_line.push_str(&line[close_col..]);
            out_lines.push(updated_line);
        } else {
            out_lines.push(String::from(line));
        }
    }

    if let Some(tgt) = target_clean
        && !target_bus_found
    {
        let decl_line = format!("{tgt} = Bus({clean_track})");
        let insert_idx = TopLevelScanState::find_top_level_decl_insert_line(&out_lines, false);
        out_lines.insert(insert_idx, decl_line);
    }

    let mut joined = out_lines.join("\n");
    if !joined.ends_with('\n') {
        joined.push('\n');
    }
    Ok(joined)
}

/// Persists per-track stereo width (`0.0..=2.0`) canonically via `.width(width: <val>)` on `track_id`.
///
/// # Errors
/// Returns an error if `track_id` cannot be located or width is non-finite.
pub fn set_track_stereo_width_in_source(
    source: &str,
    track_id: &str,
    width: f64,
) -> Result<String, String> {
    if !width.is_finite() {
        return Err(String::from("Stereo width must be finite"));
    }
    let clamped = (width.clamp(0.0, 2.0) * 100.0).round() / 100.0;
    let clean_track = track_id.trim();
    let chain = crate::lens::devices::extract_track_device_chain(source, clean_track)?;
    if let Some(existing) = chain
        .devices
        .iter()
        .find(|d| d.method_name.eq_ignore_ascii_case("width"))
    {
        if (clamped - 1.0).abs() < 1e-3 && !existing.args_text.contains("haas") {
            let res = crate::lens::devices::remove_device_from_chain(
                source,
                clean_track,
                existing.slot_index,
            )?;
            return Ok(res.new_source);
        }
        let replacement = format!(".width(width: {clamped:.2})");
        let res = crate::lens::apply_surgical_replacement(
            source,
            existing.span.start_byte,
            existing.span.end_byte,
            replacement,
        )?;
        return Ok(res.new_source);
    }
    if (clamped - 1.0).abs() < 1e-3 {
        return Ok(String::from(source));
    }
    let call = format!(".width(width: {clamped:.2})");
    let res = crate::lens::devices::insert_device_in_chain(
        source,
        clean_track,
        &call,
        chain.devices.len(),
    )?;
    Ok(res.new_source)
}

/// Extracts [`TrackMixExtensions`] (Bus routing, `.width(...)`, phase invert, pre-fader sends) for `track_id`.
#[must_use]
pub fn extract_track_mix_extensions(source: &str, track_id: &str) -> TrackMixExtensions {
    let clean = track_id.trim();
    let mut ext = TrackMixExtensions::default();
    if clean.is_empty() {
        return ext;
    }

    for (bus_name, members) in list_declared_buses_in_source(source) {
        if members.iter().any(|m| m.eq_ignore_ascii_case(clean)) {
            ext.output_bus = Some(bus_name);
            break;
        }
    }

    match crate::lens::devices::extract_track_device_chain(source, clean) {
        Ok(chain) => {
            if let Some(w_dev) = chain
                .devices
                .iter()
                .find(|d| d.method_name.eq_ignore_ascii_case("width"))
            {
                let args = w_dev.args_text.trim();
                let val_str = args
                    .split(',')
                    .find_map(|part| {
                        let p = part.trim();
                        if let Some((_, rhs)) = p.split_once(':') {
                            if p.trim_start().starts_with("width") {
                                Some(rhs.trim())
                            } else {
                                None
                            }
                        } else if !p.is_empty() {
                            Some(p)
                        } else {
                            None
                        }
                    })
                    .unwrap_or("");
                match val_str.parse::<f64>() {
                    Ok(parsed) if parsed.is_finite() => {
                        ext.stereo_width = Some(parsed.clamp(0.0, 2.0));
                    }
                    Ok(_) => {}
                    Err(parse_err) => {
                        tracing::trace!(track = clean, error = %parse_err, "Non-numeric width arg");
                    }
                }
            }
        }
        Err(chain_err) => {
            tracing::trace!(track = clean, error = %chain_err, "No device chain for track mix ext");
        }
    }

    for line in source.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(MIX_META_PREFIX) else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let Some(row_track) = parts.next() else {
            continue;
        };
        if !row_track.eq_ignore_ascii_case(clean) {
            continue;
        }
        for token in parts {
            if let Some(flag) = token.strip_prefix("invert_phase=") {
                ext.phase_inverted = flag.eq_ignore_ascii_case("true") || flag == "1";
            } else if let Some(bus_and_flag) = token.strip_prefix("pre_fader:")
                && let Some((bus, flag)) = bus_and_flag.split_once('=')
            {
                let is_pre = flag.eq_ignore_ascii_case("true") || flag == "1";
                if is_pre
                    && !ext
                        .pre_fader_sends
                        .iter()
                        .any(|b| b.eq_ignore_ascii_case(bus))
                {
                    ext.pre_fader_sends.push(String::from(bus));
                }
            }
        }
    }
    ext
}

fn upsert_mix_meta_line(source: &str, track_id: &str, ext: &TrackMixExtensions) -> String {
    let clean = track_id.trim();
    let mut tokens = Vec::new();
    if ext.phase_inverted {
        tokens.push(String::from("invert_phase=true"));
    }
    for bus in &ext.pre_fader_sends {
        tokens.push(format!("pre_fader:{bus}=true"));
    }

    let mut out_lines: Vec<String> = Vec::new();
    let mut replaced = false;
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(MIX_META_PREFIX)
            && rest
                .split_whitespace()
                .next()
                .is_some_and(|t| t.eq_ignore_ascii_case(clean))
        {
            if !tokens.is_empty() && !replaced {
                out_lines.push(format!("{MIX_META_PREFIX}{clean} {}", tokens.join(" ")));
                replaced = true;
            }
            continue;
        }
        out_lines.push(String::from(line));
    }
    if !tokens.is_empty() && !replaced {
        out_lines.push(format!("{MIX_META_PREFIX}{clean} {}", tokens.join(" ")));
    }
    let mut joined = out_lines.join("\n");
    if !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

/// Persists per-track phase inversion (`Ø`) in `source` while preserving canonical `.tona` compilation.
///
/// # Errors
/// Returns an error if `track_id` is empty.
pub fn set_track_phase_invert_in_source(
    source: &str,
    track_id: &str,
    inverted: bool,
) -> Result<String, String> {
    let clean = track_id.trim();
    if clean.is_empty() {
        return Err(String::from("Track identifier must not be empty"));
    }
    let mut ext = extract_track_mix_extensions(source, clean);
    ext.phase_inverted = inverted;
    Ok(upsert_mix_meta_line(source, clean, &ext))
}

/// Persists per-send pre/post-fader toggle (`pre_fader`) for `(track_id, send_bus)` in `source`.
///
/// # Errors
/// Returns an error if `track_id` or `send_bus` is empty.
pub fn set_track_send_pre_fader_in_source(
    source: &str,
    track_id: &str,
    send_bus: &str,
    pre_fader: bool,
) -> Result<String, String> {
    let clean_track = track_id.trim();
    let clean_bus = send_bus.trim();
    if clean_track.is_empty() || clean_bus.is_empty() {
        return Err(String::from(
            "Track and send bus identifiers must not be empty",
        ));
    }
    let mut ext = extract_track_mix_extensions(source, clean_track);
    ext.pre_fader_sends
        .retain(|b| !b.eq_ignore_ascii_case(clean_bus));
    if pre_fader {
        ext.pre_fader_sends.push(String::from(clean_bus));
    }
    Ok(upsert_mix_meta_line(source, clean_track, &ext))
}
