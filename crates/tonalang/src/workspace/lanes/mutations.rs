//! Lane-workspace join and mutation operations (`join_lane_files`, `add_lane`, `rename_lane`, `delete_lane`, `reorder_lanes`, `M13.2`).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{
    BlockText, LaneFile, LaneWorkspace, MixRowSlot, SectionRowSlot, finalize_workspace,
    item_inline_group_id, lane_file_path, lookup_exploded_decl_orders, lookup_exploded_mix_orders,
    lookup_exploded_section_orders, lookup_exploded_stmt_orders, parse_block_text,
    render_grouped_pieces, section_header_without_length,
};
use crate::{
    audio_engine_bridge::{is_known_audio_module, resolve_canonical_module},
    formatter::{format_script, tona_fmt},
    lexer::Lexer,
    parser::Parser,
    types::{Expression, Statement, TokenType},
    workspace::{
        composition, derive_track_id_from_path,
        manifest::DEFAULT_MASTER_SOURCE,
        ownership::{ItemKind, LaneWorkspaceError, is_track_ident_token, segment_items},
    },
};

struct CollectedLaneParts {
    decls: Vec<(String, (ItemKind, bool, String))>,
    stmts: Vec<(String, (ItemKind, bool, String))>,
    mix_rows: Vec<(String, String)>,
    sections: Vec<(String, Vec<(String, String)>)>,
    song_rows: Vec<String>,
}

#[must_use]
fn collect_lane_join_parts(lanes: &[LaneFile]) -> CollectedLaneParts {
    let mut parts = CollectedLaneParts {
        decls: Vec::new(),
        stmts: Vec::new(),
        mix_rows: Vec::new(),
        sections: Vec::new(),
        song_rows: Vec::new(),
    };
    for lane in lanes {
        let seg = segment_items(&lane.source);
        for item in &seg.items {
            let text = lane.source[item.comment_start..item.end]
                .trim_end()
                .to_string();
            match &item.kind {
                ItemKind::Track { .. } | ItemKind::Binding { .. } => {
                    parts
                        .decls
                        .push((lane.track.clone(), (item.kind.clone(), false, text)));
                }
                ItemKind::Mix => parts.mix_rows.extend(
                    parse_block_text(&lane.source, item)
                        .rows
                        .into_iter()
                        .map(|r| (lane.track.clone(), r)),
                ),
                ItemKind::Song => parts
                    .song_rows
                    .extend(parse_block_text(&lane.source, item).rows),
                ItemKind::Section { name, .. } => {
                    let clean = composition::clean_section_name(name);
                    let tagged: Vec<(String, String)> = parse_block_text(&lane.source, item)
                        .rows
                        .into_iter()
                        .map(|r| (lane.track.clone(), r))
                        .collect();
                    if let Some((_, existing)) =
                        parts.sections.iter_mut().find(|(n, _)| n == &clean)
                    {
                        existing.extend(tagged);
                    } else {
                        parts.sections.push((clean, tagged));
                    }
                }
                ItemKind::Comment => {}
                _ => parts
                    .stmts
                    .push((lane.track.clone(), (item.kind.clone(), false, text))),
            }
        }
    }
    parts
}

#[must_use]
fn merge_mix_rows_with_slots(
    ws: &LaneWorkspace,
    main_rows: Vec<String>,
    tagged_lane_rows: &[(String, String)],
) -> Vec<String> {
    if let Some(slots) = lookup_exploded_mix_orders(ws) {
        let mut main_iter = main_rows.iter();
        let mut used_lane = alloc::vec![false; tagged_lane_rows.len()];
        let mut reconstructed = Vec::with_capacity(main_rows.len() + tagged_lane_rows.len());
        let mut last_lane_pos: Option<usize> = None;
        for slot in &slots {
            match slot {
                MixRowSlot::Main => {
                    if let Some(r) = main_iter.next() {
                        reconstructed.push(r.clone());
                    }
                }
                MixRowSlot::Lane(owner) => {
                    if let Some((idx, (_, r))) = tagged_lane_rows
                        .iter()
                        .enumerate()
                        .find(|(idx, (t, _))| !used_lane[*idx] && t == owner)
                    {
                        used_lane[idx] = true;
                        reconstructed.push(r.clone());
                        last_lane_pos = Some(reconstructed.len());
                    }
                }
            }
        }
        let mut insert_at = last_lane_pos.unwrap_or(reconstructed.len());
        for (idx, (_, r)) in tagged_lane_rows.iter().enumerate() {
            if !used_lane[idx] {
                reconstructed.insert(insert_at, r.clone());
                insert_at += 1;
            }
        }
        reconstructed.extend(main_iter.cloned());
        return reconstructed;
    }
    let mut fallback: Vec<String> = tagged_lane_rows.iter().map(|(_, r)| r.clone()).collect();
    fallback.extend(main_rows);
    fallback
}

#[must_use]
fn merge_section_rows_with_slots(
    ws: &LaneWorkspace,
    clean_section: &str,
    main_rows: Vec<String>,
    tagged_lane_rows: &[(String, String)],
) -> Vec<String> {
    if let Some(slots) = lookup_exploded_section_orders(ws, clean_section) {
        let main_slot_count = slots
            .iter()
            .filter(|s| matches!(s, SectionRowSlot::Main))
            .count();
        let lane_slot_count = slots.len().saturating_sub(main_slot_count);
        if main_slot_count == main_rows.len() && lane_slot_count == tagged_lane_rows.len() {
            let mut main_iter = main_rows.iter();
            let mut used_lane = alloc::vec![false; tagged_lane_rows.len()];
            let mut reconstructed = Vec::with_capacity(slots.len());
            let mut exact = true;
            for slot in &slots {
                match slot {
                    SectionRowSlot::Main => {
                        if let Some(r) = main_iter.next() {
                            reconstructed.push(r.clone());
                        } else {
                            exact = false;
                            break;
                        }
                    }
                    SectionRowSlot::Lane(owner) => {
                        if let Some((idx, (_, r))) = tagged_lane_rows
                            .iter()
                            .enumerate()
                            .find(|(idx, (t, _))| !used_lane[*idx] && t == owner)
                        {
                            used_lane[idx] = true;
                            reconstructed.push(r.clone());
                        } else {
                            exact = false;
                            break;
                        }
                    }
                }
            }
            if exact {
                return reconstructed;
            }
        }
    }
    let mut fallback = main_rows;
    fallback.extend(tagged_lane_rows.iter().map(|(_, r)| r.clone()));
    fallback
}

#[must_use]
fn render_headless_block(header: String, rows: Vec<String>) -> String {
    BlockText {
        header,
        header_comment: None,
        rows,
    }
    .render(false)
}

/// Joins a [`LaneWorkspace`] back into a single canonical `main.tona` source string (`M13.2`).
#[must_use]
pub fn join_lane_files(ws: &LaneWorkspace) -> String {
    if ws.lanes.is_empty() {
        return tona_fmt(&ws.main_source);
    }
    let parts = collect_lane_join_parts(&ws.lanes);
    let main_seg = segment_items(&ws.main_source);
    let mut out_pieces: Vec<(ItemKind, bool, String)> = Vec::new();
    if main_seg.header_end > 0 {
        let header = ws.main_source[..main_seg.header_end].trim_end();
        if !header.is_empty() {
            out_pieces.push((ItemKind::Comment, false, header.to_string()));
        }
    }
    let lane_paths: Vec<&str> = ws.lanes.iter().map(|l| l.path.as_str()).collect();
    let mut state = JoinMergeState::new(ws, &parts);
    let mut prev_end = main_seg.header_end;
    let mut prev_kept_inline_group: Option<u8> = None;

    for item in &main_seg.items {
        let raw_had_blank = prev_end > 0 && prev_end < item.comment_start;
        prev_end = item.end;
        if let ItemKind::Use { path } = &item.kind
            && (lane_paths.contains(&path.as_str())
                || ws
                    .lanes
                    .iter()
                    .any(|l| l.track == derive_track_id_from_path(path)))
        {
            continue;
        }
        let item_text = ws.main_source[item.comment_start..item.end].trim_end();
        let cur_inline_group = item_inline_group_id(&item.kind, item_text);
        let intra_group_blank = raw_had_blank
            && prev_kept_inline_group.is_some()
            && prev_kept_inline_group == cur_inline_group;
        prev_kept_inline_group = cur_inline_group;

        if matches!(item.kind, ItemKind::Track { .. }) || cur_inline_group == Some(4) {
            state.emit_decls_before_group4_main(&parts, &mut out_pieces);
        } else if cur_inline_group == Some(5) {
            state.emit_stmts_before_group5_main(&parts, &mut out_pieces);
        } else if matches!(
            item.kind,
            ItemKind::Mix | ItemKind::Section { .. } | ItemKind::Song | ItemKind::Live
        ) {
            state.flush_stmts(&parts, &mut out_pieces);
        }

        state.merge_main_item(
            ws,
            item,
            item_text,
            intra_group_blank,
            &parts,
            &mut out_pieces,
        );
    }

    state.append_remaining(ws, parts, &mut out_pieces);
    tona_fmt(&render_grouped_pieces(&out_pieces))
}

struct JoinMergeState {
    decl_slots: Option<Vec<MixRowSlot>>,
    decl_slot_cursor: usize,
    used_decls: Vec<bool>,
    stmt_slots: Option<Vec<MixRowSlot>>,
    stmt_slot_cursor: usize,
    used_stmts: Vec<bool>,
    inserted_decls: bool,
    inserted_stmts: bool,
    merged_mix: bool,
    merged_song: bool,
    seen_sections: Vec<String>,
}

impl JoinMergeState {
    #[must_use]
    fn new(ws: &LaneWorkspace, parts: &CollectedLaneParts) -> Self {
        Self {
            decl_slots: lookup_exploded_decl_orders(ws),
            decl_slot_cursor: 0,
            used_decls: alloc::vec![false; parts.decls.len()],
            stmt_slots: lookup_exploded_stmt_orders(ws),
            stmt_slot_cursor: 0,
            used_stmts: alloc::vec![false; parts.stmts.len()],
            inserted_decls: false,
            inserted_stmts: false,
            merged_mix: false,
            merged_song: false,
            seen_sections: Vec::new(),
        }
    }

    fn emit_decls_before_group4_main(
        &mut self,
        parts: &CollectedLaneParts,
        out_pieces: &mut Vec<(ItemKind, bool, String)>,
    ) {
        if self.inserted_decls {
            return;
        }
        let Some(ref slots) = self.decl_slots else {
            self.flush_decls(parts, out_pieces);
            return;
        };
        while self.decl_slot_cursor < slots.len() {
            match &slots[self.decl_slot_cursor] {
                MixRowSlot::Lane(owner) => {
                    self.decl_slot_cursor += 1;
                    if let Some((idx, (_, piece))) = parts
                        .decls
                        .iter()
                        .enumerate()
                        .find(|(idx, (t, _))| !self.used_decls[*idx] && t == owner)
                    {
                        self.used_decls[idx] = true;
                        out_pieces.push(piece.clone());
                    }
                }
                MixRowSlot::Main => {
                    self.decl_slot_cursor += 1;
                    break;
                }
            }
        }
    }

    fn flush_decls(
        &mut self,
        parts: &CollectedLaneParts,
        out_pieces: &mut Vec<(ItemKind, bool, String)>,
    ) {
        if self.inserted_decls {
            return;
        }
        if let Some(ref slots) = self.decl_slots {
            while self.decl_slot_cursor < slots.len() {
                if let MixRowSlot::Lane(owner) = &slots[self.decl_slot_cursor]
                    && let Some((idx, (_, piece))) = parts
                        .decls
                        .iter()
                        .enumerate()
                        .find(|(idx, (t, _))| !self.used_decls[*idx] && t == owner)
                {
                    self.used_decls[idx] = true;
                    out_pieces.push(piece.clone());
                }
                self.decl_slot_cursor += 1;
            }
        }
        for (idx, (_, piece)) in parts.decls.iter().enumerate() {
            if !self.used_decls[idx] {
                self.used_decls[idx] = true;
                out_pieces.push(piece.clone());
            }
        }
        self.inserted_decls = true;
    }

    fn emit_stmts_before_group5_main(
        &mut self,
        parts: &CollectedLaneParts,
        out_pieces: &mut Vec<(ItemKind, bool, String)>,
    ) {
        self.flush_decls(parts, out_pieces);
        if self.inserted_stmts {
            return;
        }
        let Some(ref slots) = self.stmt_slots else {
            self.flush_stmts(parts, out_pieces);
            return;
        };
        while self.stmt_slot_cursor < slots.len() {
            match &slots[self.stmt_slot_cursor] {
                MixRowSlot::Lane(owner) => {
                    self.stmt_slot_cursor += 1;
                    if let Some((idx, (_, piece))) = parts
                        .stmts
                        .iter()
                        .enumerate()
                        .find(|(idx, (t, _))| !self.used_stmts[*idx] && t == owner)
                    {
                        self.used_stmts[idx] = true;
                        out_pieces.push(piece.clone());
                    }
                }
                MixRowSlot::Main => {
                    self.stmt_slot_cursor += 1;
                    break;
                }
            }
        }
    }

    fn flush_stmts(
        &mut self,
        parts: &CollectedLaneParts,
        out_pieces: &mut Vec<(ItemKind, bool, String)>,
    ) {
        self.flush_decls(parts, out_pieces);
        if self.inserted_stmts {
            return;
        }
        if let Some(ref slots) = self.stmt_slots {
            while self.stmt_slot_cursor < slots.len() {
                if let MixRowSlot::Lane(owner) = &slots[self.stmt_slot_cursor]
                    && let Some((idx, (_, piece))) = parts
                        .stmts
                        .iter()
                        .enumerate()
                        .find(|(idx, (t, _))| !self.used_stmts[*idx] && t == owner)
                {
                    self.used_stmts[idx] = true;
                    out_pieces.push(piece.clone());
                }
                self.stmt_slot_cursor += 1;
            }
        }
        for (idx, (_, piece)) in parts.stmts.iter().enumerate() {
            if !self.used_stmts[idx] {
                self.used_stmts[idx] = true;
                out_pieces.push(piece.clone());
            }
        }
        self.inserted_stmts = true;
    }

    fn merge_main_item(
        &mut self,
        ws: &LaneWorkspace,
        item: &crate::workspace::ownership::SourceItem,
        item_text: &str,
        intra_group_blank: bool,
        parts: &CollectedLaneParts,
        out_pieces: &mut Vec<(ItemKind, bool, String)>,
    ) {
        match &item.kind {
            ItemKind::Mix => {
                let mut block = parse_block_text(&ws.main_source, item);
                if !state_merged_mix(self) {
                    block.rows = merge_mix_rows_with_slots(ws, block.rows, &parts.mix_rows);
                    self.merged_mix = true;
                }
                let prefix = &ws.main_source[item.comment_start..item.start];
                out_pieces.push((
                    ItemKind::Mix,
                    true,
                    format!("{prefix}{}", block.render(false)),
                ));
            }
            ItemKind::Section { name, .. } => {
                self.flush_mix_if_needed(ws, parts, out_pieces);
                let clean = composition::clean_section_name(name);
                let mut block = parse_block_text(&ws.main_source, item);
                if !self.seen_sections.contains(&clean) {
                    if let Some((_, tagged_rows)) = parts.sections.iter().find(|(n, _)| n == &clean)
                    {
                        block.rows =
                            merge_section_rows_with_slots(ws, &clean, block.rows, tagged_rows);
                    }
                    self.seen_sections.push(clean);
                }
                let prefix = &ws.main_source[item.comment_start..item.start];
                out_pieces.push((
                    item.kind.clone(),
                    intra_group_blank,
                    format!("{prefix}{}", block.render(true)),
                ));
            }
            ItemKind::Song => {
                self.merge_song_item(ws, item, parts, out_pieces);
            }
            _ => {
                out_pieces.push((item.kind.clone(), intra_group_blank, item_text.to_string()));
            }
        }
    }

    fn flush_mix_if_needed(
        &mut self,
        ws: &LaneWorkspace,
        parts: &CollectedLaneParts,
        out_pieces: &mut Vec<(ItemKind, bool, String)>,
    ) {
        if !self.merged_mix && !parts.mix_rows.is_empty() {
            let rows = merge_mix_rows_with_slots(ws, Vec::new(), &parts.mix_rows);
            out_pieces.push((
                ItemKind::Mix,
                true,
                render_headless_block("mix".into(), rows),
            ));
            self.merged_mix = true;
        }
    }

    fn merge_song_item(
        &mut self,
        ws: &LaneWorkspace,
        item: &crate::workspace::ownership::SourceItem,
        parts: &CollectedLaneParts,
        out_pieces: &mut Vec<(ItemKind, bool, String)>,
    ) {
        self.flush_mix_if_needed(ws, parts, out_pieces);
        for (sec_name, tagged_rows) in &parts.sections {
            if !self.seen_sections.contains(sec_name) && !tagged_rows.is_empty() {
                let hdr = section_header_without_length(sec_name);
                let rows: Vec<String> = tagged_rows.iter().map(|(_, r)| r.clone()).collect();
                out_pieces.push((
                    ItemKind::Section {
                        name: sec_name.clone(),
                        has_length: false,
                    },
                    true,
                    render_headless_block(hdr, rows),
                ));
                self.seen_sections.push(sec_name.clone());
            }
        }
        let mut block = parse_block_text(&ws.main_source, item);
        if !self.merged_song {
            block.rows.extend(parts.song_rows.iter().cloned());
            self.merged_song = true;
        }
        let prefix = &ws.main_source[item.comment_start..item.start];
        out_pieces.push((
            ItemKind::Song,
            true,
            format!("{prefix}{}", block.render(false)),
        ));
    }

    fn append_remaining(
        &mut self,
        ws: &LaneWorkspace,
        parts: CollectedLaneParts,
        out_pieces: &mut Vec<(ItemKind, bool, String)>,
    ) {
        self.flush_stmts(&parts, out_pieces);
        if !self.merged_mix && !parts.mix_rows.is_empty() {
            let rows = merge_mix_rows_with_slots(ws, Vec::new(), &parts.mix_rows);
            out_pieces.push((
                ItemKind::Mix,
                true,
                render_headless_block("mix".into(), rows),
            ));
        }
        for (sec_name, tagged_rows) in parts.sections {
            if !self.seen_sections.contains(&sec_name) && !tagged_rows.is_empty() {
                let rows: Vec<String> = tagged_rows.into_iter().map(|(_, r)| r).collect();
                out_pieces.push((
                    ItemKind::Section {
                        name: sec_name.clone(),
                        has_length: false,
                    },
                    true,
                    render_headless_block(section_header_without_length(&sec_name), rows),
                ));
            }
        }
        if !self.merged_song && !parts.song_rows.is_empty() {
            out_pieces.push((
                ItemKind::Song,
                true,
                render_headless_block("song".into(), parts.song_rows),
            ));
        }
    }
}

#[must_use]
const fn state_merged_mix(state: &JoinMergeState) -> bool {
    state.merged_mix
}

pub(super) fn validate_track_name(name: &str) -> Result<(), LaneWorkspaceError> {
    if matches!(
        name,
        "mix"
            | "song"
            | "live"
            | "arrange"
            | "arrangement"
            | "perform"
            | "harmony"
            | "master"
            | "out"
            | "preset"
            | "macro"
            | "marker"
            | "at"
            | "last"
            | "every"
    ) {
        return Err(LaneWorkspaceError::InvalidTrackName(name.to_string()));
    }
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return Err(LaneWorkspaceError::InvalidTrackName(name.to_string()));
    };
    let valid_chars = first.is_ascii_lowercase()
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !valid_chars {
        return Err(LaneWorkspaceError::InvalidTrackName(name.to_string()));
    }
    let Ok(tokens) = Lexer::new(name).tokenize() else {
        return Err(LaneWorkspaceError::InvalidTrackName(name.to_string()));
    };
    let non_eof: Vec<_> = tokens
        .iter()
        .filter(|t| t.token_type != TokenType::Eof)
        .collect();
    if non_eof.len() != 1 || !is_track_ident_token(&non_eof[0].token_type) {
        return Err(LaneWorkspaceError::InvalidTrackName(name.to_string()));
    }
    Ok(())
}

fn ensure_name_available(ws: &LaneWorkspace, name: &str) -> Result<(), LaneWorkspaceError> {
    if ws.lanes.iter().any(|l| l.track.eq_ignore_ascii_case(name)) {
        return Err(LaneWorkspaceError::TrackExists(name.to_string()));
    }
    let all_sources =
        core::iter::once(ws.main_source.as_str()).chain(ws.lanes.iter().map(|l| l.source.as_str()));
    for source in all_sources {
        for item in segment_items(source).items {
            match item.kind {
                ItemKind::Track { name: existing, .. } | ItemKind::Binding { name: existing }
                    if existing.eq_ignore_ascii_case(name) =>
                {
                    return Err(LaneWorkspaceError::TrackExists(name.to_string()));
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn root_constructor_callee(expr: &Expression) -> Option<&str> {
    match expr {
        Expression::FunctionCall { callee, .. } => Some(callee.as_str()),
        Expression::MethodCall { object, .. } => root_constructor_callee(object),
        _ => None,
    }
}

fn validate_constructor_call(constructor_call: &str) -> Result<String, LaneWorkspaceError> {
    let stmt_text = format!("__probe = {}", constructor_call.trim());
    let Ok(tokens) = Lexer::new(&stmt_text).tokenize() else {
        return Err(LaneWorkspaceError::InvalidConstructor(
            constructor_call.to_string(),
        ));
    };
    let mut parser = Parser::new(tokens);
    let program = parser.parse();
    if !parser.diagnostics.is_empty() || program.body.len() != 1 {
        return Err(LaneWorkspaceError::InvalidConstructor(
            constructor_call.to_string(),
        ));
    }
    let rhs = match &program.body[0] {
        Statement::Assignment { value, .. } => Some(value),
        Statement::Declaration { init, .. } => init.as_ref(),
        _ => None,
    };
    let Some(callee) = rhs.and_then(root_constructor_callee) else {
        return Err(LaneWorkspaceError::InvalidConstructor(
            constructor_call.to_string(),
        ));
    };
    let canonical = resolve_canonical_module(callee);
    let known = is_known_audio_module(callee) || is_known_audio_module(&canonical);
    if !known {
        return Err(LaneWorkspaceError::UnknownModule(callee.to_string()));
    }
    Ok(constructor_call.trim().to_string())
}

fn insert_use_line(main_source: &str, rel_path: &str) -> String {
    let use_line = format!("use \"{rel_path}\"");
    let seg = segment_items(main_source);
    let anchor = seg
        .items
        .iter()
        .rposition(|item| matches!(item.kind, ItemKind::Use { .. }));
    let mut out = String::new();
    if let Some(idx) = anchor {
        let split_at = seg.items[idx].end;
        out.push_str(main_source[..split_at].trim_end());
        out.push('\n');
        out.push_str(&use_line);
        out.push('\n');
        let rest = &main_source[split_at..];
        if !rest.trim().is_empty() {
            if !rest.starts_with('\n') {
                out.push('\n');
            }
            out.push_str(rest);
        }
    } else if seg.header_end > 0 {
        out.push_str(main_source[..seg.header_end].trim_end());
        out.push_str("\n\n");
        out.push_str(&use_line);
        out.push_str("\n\n");
        out.push_str(main_source[seg.header_end..].trim_start());
    } else {
        out.push_str(&use_line);
        out.push_str("\n\n");
        out.push_str(main_source);
    }
    format_script(&out)
}

/// Adds a new lane file `tracks/<name>.tona` with `<name> = <constructor_call>` and inserts
/// `use "tracks/<name>.tona"` into `main.tona` (`SPEC.md` §19, `M13.2`).
///
/// # Errors
///
/// Returns [`LaneWorkspaceError`] if `name` is invalid or already exists, or `constructor_call`
/// is not a valid call to a registered module.
pub fn add_lane(
    ws: &LaneWorkspace,
    name: &str,
    constructor_call: &str,
) -> Result<LaneWorkspace, LaneWorkspaceError> {
    validate_track_name(name)?;
    ensure_name_available(ws, name)?;
    let call = validate_constructor_call(constructor_call)?;
    let path = lane_file_path(name);
    let source = format_script(&format!("{name} = {call}\n"));
    let mut next = ws.clone();
    next.main_source = insert_use_line(&ws.main_source, &path);
    next.lanes.push(LaneFile {
        track: name.to_string(),
        path,
        source,
    });
    finalize_workspace(next)
}

use super::delete_cleanup::{rewrite_identifier_in_source, strip_deleted_from_file};

/// Renames a lane across all workspace files, updating its binding, all identifier references,
/// its file path (`tracks/<new_name>.tona`), and the `use` line in `main.tona` (`M13.2`).
///
/// # Errors
///
/// Returns [`LaneWorkspaceError`] if `old_name` does not exist, `new_name` is invalid or taken,
/// or any file fails to compile after renaming.
pub fn rename_lane(
    ws: &LaneWorkspace,
    old_name: &str,
    new_name: &str,
) -> Result<LaneWorkspace, LaneWorkspaceError> {
    let Some(lane_idx) = ws.lanes.iter().position(|l| l.track == old_name) else {
        return Err(LaneWorkspaceError::UnknownTrack(old_name.to_string()));
    };
    validate_track_name(new_name)?;
    if old_name == new_name {
        return finalize_workspace(ws.clone());
    }
    ensure_name_available(ws, new_name)?;

    let old_path = ws.lanes[lane_idx].path.clone();
    let new_path = lane_file_path(new_name);
    let mut main_rewritten =
        rewrite_identifier_in_source(DEFAULT_MASTER_SOURCE, &ws.main_source, old_name, new_name)?;
    main_rewritten = main_rewritten.replace(&format!("\"{old_path}\""), &format!("\"{new_path}\""));

    let mut lanes = Vec::with_capacity(ws.lanes.len());
    for (idx, lane) in ws.lanes.iter().enumerate() {
        let source = rewrite_identifier_in_source(&lane.path, &lane.source, old_name, new_name)?;
        let (track, path) = if idx == lane_idx {
            (new_name.to_string(), new_path.clone())
        } else {
            (lane.track.clone(), lane.path.clone())
        };
        lanes.push(LaneFile {
            track,
            path,
            source,
        });
    }
    finalize_workspace(LaneWorkspace {
        main_source: main_rewritten,
        lanes,
    })
}

/// Deletes a lane file `tracks/<name>.tona`, removes its `use` line from `main.tona`, and strips
/// references to `<name>` across the workspace (`M13.2`).
///
/// # Errors
///
/// Returns [`LaneWorkspaceError`] if `name` does not exist or the resulting workspace fails to compile.
pub fn delete_lane(ws: &LaneWorkspace, name: &str) -> Result<LaneWorkspace, LaneWorkspaceError> {
    let Some(lane_idx) = ws.lanes.iter().position(|l| l.track == name) else {
        return Err(LaneWorkspaceError::UnknownTrack(name.to_string()));
    };
    let deleted_path = ws.lanes[lane_idx].path.clone();
    let main_source =
        strip_deleted_from_file(DEFAULT_MASTER_SOURCE, &ws.main_source, name, &deleted_path)?;
    let mut lanes = Vec::with_capacity(ws.lanes.len().saturating_sub(1));
    for (idx, lane) in ws.lanes.iter().enumerate() {
        if idx == lane_idx {
            continue;
        }
        let cleaned = strip_deleted_from_file(&lane.path, &lane.source, name, &deleted_path)?;
        lanes.push(LaneFile {
            track: lane.track.clone(),
            path: lane.path.clone(),
            source: cleaned,
        });
    }
    finalize_workspace(LaneWorkspace { main_source, lanes })
}

/// Reorders the lanes of `ws` and the corresponding `use` lines in `main.tona` (`M13.2`).
///
/// # Errors
///
/// Returns [`LaneWorkspaceError::InvalidLaneOrder`] if `new_order` is not a permutation of the
/// workspace's current lane names.
pub fn reorder_lanes(
    ws: &LaneWorkspace,
    new_order: &[String],
) -> Result<LaneWorkspace, LaneWorkspaceError> {
    if new_order.len() != ws.lanes.len() {
        return Err(LaneWorkspaceError::InvalidLaneOrder);
    }
    let mut reordered = Vec::with_capacity(ws.lanes.len());
    for track in new_order {
        let Some(lane) = ws.lane(track) else {
            return Err(LaneWorkspaceError::InvalidLaneOrder);
        };
        if reordered.iter().any(|l: &LaneFile| l.track == *track) {
            return Err(LaneWorkspaceError::InvalidLaneOrder);
        }
        reordered.push(lane.clone());
    }

    let lane_paths: Vec<&str> = ws.lanes.iter().map(|l| l.path.as_str()).collect();
    let seg = segment_items(&ws.main_source);
    let mut out_pieces = Vec::new();
    if seg.header_end > 0 {
        let header = ws.main_source[..seg.header_end].trim_end();
        if !header.is_empty() {
            out_pieces.push(header.to_string());
        }
    }
    let mut emitted_uses = false;
    for item in &seg.items {
        if let ItemKind::Use { path } = &item.kind
            && (lane_paths.contains(&path.as_str())
                || ws
                    .lanes
                    .iter()
                    .any(|l| l.track == derive_track_id_from_path(path)))
        {
            if !emitted_uses {
                let block = reordered
                    .iter()
                    .map(|l| format!("use \"{}\"", l.path))
                    .collect::<Vec<_>>()
                    .join("\n");
                out_pieces.push(block);
                emitted_uses = true;
            }
            continue;
        }
        out_pieces.push(
            ws.main_source[item.comment_start..item.end]
                .trim_end()
                .to_string(),
        );
    }
    finalize_workspace(LaneWorkspace {
        main_source: format_script(&out_pieces.join("\n\n")),
        lanes: reordered,
    })
}
