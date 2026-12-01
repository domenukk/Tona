//! Switchable `StudioBackendMode`, Offline-to-Online `jj` Rebase Sync, HMAC `CapabilityToken` (`SessionRole`),
//! and Strict `@Agent` Non-Execution Guard (`Tracks AP.1, AP.2`).

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq as _;

use super::{
    CollabServerEvent, SessionStorageBackend,
    comments::{
        self, AgentAuditionProposal, CommentAnchor, CommentThread, handle_agent_comment_mention,
    },
    compute_sha256_hex, current_unix_ms, span_ot_dag, types,
};
use crate::workspace::{JjCommitId, TonaJjRepo, TonaWorkspace, compute_sha256_bytes_hex};

pub mod session_actor;
pub use session_actor::*;

const HMAC_SHA256_BLOCK_SIZE: usize = 64;
const HMAC_IPAD_BYTE: u8 = 0x36;
const HMAC_OPAD_BYTE: u8 = 0x5C;
const DEFAULT_GATEWAY_SAMPLE_RATE: f32 = 22_050.0;

/// Switchable backend topology for the DAW (`Track AP.1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioBackendMode {
    LocalOfflineOnly,
    EmbeddedLanHost,
    CustomRemoteServer,
}

/// Cryptographic and session role assigned to a participant (`Track AP.2`, `M8.5`).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SessionRole {
    ReadOnlyViewer = 0,
    Viewer = 1,
    CommentOnly = 2,
    Jammer = 3,
    #[default]
    Producer = 4,
    Owner = 5,
}

/// Canonical role alias for `SessionActor` RBAC enforcement (`M8.5`).
pub type CollabRole = SessionRole;

impl SessionRole {
    #[must_use]
    pub const fn is_viewer(self) -> bool {
        matches!(self, Self::ReadOnlyViewer | Self::Viewer)
    }
    #[must_use]
    pub const fn is_jammer(self) -> bool {
        matches!(self, Self::Jammer)
    }
    #[must_use]
    pub const fn is_producer(self) -> bool {
        matches!(self, Self::Producer | Self::Owner)
    }
    #[must_use]
    pub const fn can_write_ast(self) -> bool {
        (self as u8) >= (Self::Jammer as u8)
    }
    #[must_use]
    pub const fn can_manage_roles_and_delete_tracks(self) -> bool {
        (self as u8) >= (Self::Producer as u8)
    }
    #[must_use]
    pub const fn can_post_comment(self) -> bool {
        (self as u8) >= (Self::CommentOnly as u8)
    }
    #[must_use]
    pub const fn can_auto_trigger_agent(self, policy: AgentRoomPolicy) -> bool {
        (self as u8) >= (Self::Producer as u8)
            && matches!(policy, AgentRoomPolicy::AutoDraftOnProducerMention)
    }
}

/// Normalizes a peer ID or `@handle` into a canonical lowercase key without leading `@`.
#[must_use]
pub fn normalize_peer_handle(raw: &str) -> String {
    raw.trim().trim_start_matches('@').to_ascii_lowercase()
}

/// Returns `true` iff both `lock_owner` and `peer_id` normalize to identical non-empty handles.
///
/// Treats empty / `"@"` lock owners or caller peer IDs as invalid and unmatchable (fail-closed).
#[must_use]
pub(crate) fn peer_matches_lock_owner(lock_owner: &str, peer_id: &str) -> bool {
    let norm_owner = normalize_peer_handle(lock_owner);
    let norm_peer = normalize_peer_handle(peer_id);
    !norm_owner.is_empty() && !norm_peer.is_empty() && norm_owner == norm_peer
}

/// Formats a peer handle with a leading `@` prefix (e.g. `"alice"` -> `"@alice"`).
#[must_use]
pub fn format_at_handle(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('@') {
        String::from(trimmed)
    } else {
        format!("@{trimmed}")
    }
}

/// Clamps `byte_idx` downward to the nearest valid UTF-8 character boundary in `source`.
#[must_use]
pub fn clamp_floor_char_boundary(source: &str, byte_idx: usize) -> usize {
    let mut idx = byte_idx.min(source.len());
    while idx > 0 && !source.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Clamps `byte_idx` upward to the nearest valid UTF-8 character boundary in `source`.
#[must_use]
pub fn clamp_ceil_char_boundary(source: &str, byte_idx: usize) -> usize {
    let mut idx = byte_idx.min(source.len());
    while idx < source.len() && !source.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

const NON_TRACK_KEYWORDS: &[&str] = &[
    "bpm",
    "root",
    "scale",
    "meter",
    "mix",
    "song",
    "live",
    "section",
    "loop",
    "import",
    "use",
    "macro",
    "automix",
    "mastering",
    "marker",
    "groove",
    "swing",
    "launch",
    "tempo",
];

const ROLE_LOCK_ANYONE: &str = "anyone";
const ROLE_LOCK_UNLOCKED: &str = "unlocked";
const ROLE_LOCK_NONE: &str = "none";
const ROLE_LOCK_LOCKED: &str = "locked";

fn push_unique_ci(out: &mut Vec<String>, candidate: String) {
    if !candidate.is_empty()
        && !out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&candidate))
    {
        out.push(candidate);
    }
}

fn extract_role_lock_comment_track(line: &str) -> Option<String> {
    let after = line.trim_start().strip_prefix("//")?;
    let rest = after.trim_start().strip_prefix("role_lock:")?;
    let raw_tid = rest.split_whitespace().next()?;
    let clean = raw_tid
        .trim()
        .trim_start_matches("tracks/")
        .trim_end_matches(".tona");
    (!clean.is_empty()).then(|| String::from(clean))
}

fn is_mix_or_song_row_rest(rest: &str) -> bool {
    let Some(first) = rest.chars().next() else {
        return false;
    };
    if first.is_ascii_digit() || matches!(first, '+' | '-' | '#' | '"' | '\'') {
        return true;
    }
    let head_word: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if !head_word.is_empty() && rest[head_word.len()..].trim_start().starts_with(':') {
        return true;
    }
    matches!(
        head_word.to_ascii_lowercase().as_str(),
        "mute"
            | "solo"
            | "pan"
            | "gain"
            | "send"
            | "send_1"
            | "send_2"
            | "vol"
            | "volume"
            | "reverb"
            | "delay"
            | "color"
            | "bus"
            | "out"
            | "fx"
            | "aux"
            | "dim"
            | "arm"
            | "rec"
            | "width"
            | "phase"
            | "invert"
    )
}

fn extract_leading_non_keyword_ident(line: &str) -> Option<(String, &str)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('#') {
        return None;
    }
    let stripped = trimmed
        .strip_prefix("let ")
        .or_else(|| trimmed.strip_prefix("synth "))
        .or_else(|| trimmed.strip_prefix("effect "))
        .or_else(|| trimmed.strip_prefix("sample "))
        .unwrap_or(trimmed)
        .trim_start();
    let ident: String = stripped
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if ident.is_empty()
        || NON_TRACK_KEYWORDS
            .iter()
            .any(|kw| kw.eq_ignore_ascii_case(&ident))
    {
        return None;
    }
    let ident_len = ident.len();
    Some((ident, &stripped[ident_len..]))
}

fn extract_line_track_identifier(line: &str) -> Option<String> {
    let (ident, after_ident) = extract_leading_non_keyword_ident(line)?;
    let has_ws = after_ident.starts_with(char::is_whitespace);
    let rest = after_ident.trim_start();
    let matches_direct = rest.starts_with('=')
        || rest.starts_with('[')
        || rest.starts_with('.')
        || rest.starts_with('>')
        || rest.starts_with("->")
        || rest.starts_with(':');
    let matches_row = has_ws && is_mix_or_song_row_rest(rest);
    (matches_direct || matches_row).then_some(ident)
}

fn extract_enclosing_track_head(line: &str) -> Option<String> {
    let (ident, after_ident) = extract_leading_non_keyword_ident(line)?;
    let rest = after_ident.trim_start();
    let is_head = (rest.starts_with('=') && !rest.starts_with("=="))
        || rest.starts_with('[')
        || rest.starts_with('.')
        || rest.starts_with('>')
        || rest.starts_with("->");
    is_head.then_some(ident)
}

fn is_section_or_top_block_header(code: &str) -> bool {
    let trimmed = code.trim();
    if trimmed.starts_with('#') {
        return true;
    }
    let head: String = trimmed
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let after = trimmed[head.len()..].trim_start();
    matches!(
        head.to_ascii_lowercase().as_str(),
        "song" | "mix" | "live" | "section" | "loop" | "automix" | "mastering"
    ) && (after.is_empty() || after.starts_with('{') || after.ends_with('{'))
}

fn is_mix_or_song_block_header(code: &str) -> bool {
    let trimmed = code.trim();
    let head: String = trimmed
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    matches!(head.to_ascii_lowercase().as_str(), "mix" | "song") && trimmed.ends_with('{')
}

fn is_inside_mix_or_song_block(lines: &[&str], line_idx: usize) -> bool {
    let mut brace_depth: isize = 0;
    for idx in (0..line_idx).rev() {
        let prev = lines[idx].trim();
        if prev.is_empty() || prev.starts_with("//") {
            continue;
        }
        let prev_code = prev.split("//").next().unwrap_or(prev).trim_end();
        let (_, _, dbr) = line_delimiter_deltas(prev_code);
        brace_depth += dbr;
        if brace_depth > 0 {
            return is_mix_or_song_block_header(prev_code);
        }
    }
    false
}

fn extract_line_track_identifiers(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(tid) = extract_role_lock_comment_track(line) {
        push_unique_ci(&mut out, tid);
        return out;
    }
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with("//") {
        return out;
    }
    if let Some(tid) = extract_line_track_identifier(trimmed) {
        push_unique_ci(&mut out, tid);
    }
    // Inline block forms: `mix { bass -6db }`, `song { bass 1 #intro }`, `#intro { bass [C2] }`.
    if let Some(open_idx) = trimmed.find('{') {
        let before_open = trimmed[..open_idx].trim();
        let in_inline_mix_or_song =
            before_open.eq_ignore_ascii_case("mix") || before_open.eq_ignore_ascii_case("song");
        let after_open = &trimmed[open_idx + 1..];
        let inner = after_open
            .rfind('}')
            .map_or(after_open, |close_idx| &after_open[..close_idx]);
        for seg in inner.split(';') {
            if let Some(tid) = extract_line_track_identifier(seg) {
                push_unique_ci(&mut out, tid);
            } else if in_inline_mix_or_song
                && let Some((tid, after)) = extract_leading_non_keyword_ident(seg)
                && !after.trim().is_empty()
            {
                push_unique_ci(&mut out, tid);
            }
        }
    }
    out
}

const fn line_delimiter_deltas(line: &str) -> (isize, isize, isize) {
    let mut paren = 0isize;
    let mut bracket = 0isize;
    let mut brace = 0isize;
    let mut in_str = false;
    let mut prev_escape = false;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' && !prev_escape {
                prev_escape = true;
            } else {
                if b == b'"' && !prev_escape {
                    in_str = false;
                }
                prev_escape = false;
            }
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            break;
        }
        match b {
            b'"' => in_str = true,
            b'(' => paren += 1,
            b')' => paren -= 1,
            b'[' => bracket += 1,
            b']' => bracket -= 1,
            b'{' => brace += 1,
            b'}' => brace -= 1,
            _ => {}
        }
        i += 1;
    }
    (paren, bracket, brace)
}

fn is_continuation_prefix(trimmed: &str) -> bool {
    trimmed.starts_with('.')
        || trimmed.starts_with('>')
        || trimmed.starts_with("->")
        || trimmed.starts_with('|')
        || trimmed.starts_with(')')
        || trimmed.starts_with(']')
        || trimmed.starts_with('}')
        || trimmed.starts_with(',')
}

fn line_ends_with_continuation(trimmed: &str) -> bool {
    let code = trimmed.split("//").next().unwrap_or(trimmed).trim_end();
    (code.ends_with('=') && !code.ends_with("=="))
        || code.ends_with("->")
        || code.ends_with('>')
        || code.ends_with('.')
}

/// Scans upward from `line_idx` to locate the enclosing track declaration or method chain
/// when `lines[line_idx]` is an indented argument/element inside an unclosed `(...)`/`[...]`/`{...}`
/// or a `.method(...)` / `> effect` continuation line.
#[must_use]
pub(crate) fn infer_enclosing_track_for_line(lines: &[&str], line_idx: usize) -> Option<String> {
    let cur_trimmed = lines.get(line_idx)?.trim();
    if cur_trimmed.is_empty()
        || cur_trimmed.starts_with("//")
        || extract_enclosing_track_head(cur_trimmed).is_some()
    {
        return None;
    }
    let mut need_head = is_continuation_prefix(cur_trimmed);
    let mut paren_depth: isize = 0;
    let mut bracket_depth: isize = 0;
    let mut brace_depth: isize = 0;

    for idx in (0..line_idx).rev() {
        let prev = lines[idx].trim();
        if prev.is_empty() || prev.starts_with("//") {
            continue;
        }
        let prev_code = prev.split("//").next().unwrap_or(prev).trim_end();

        let (dp, db, dbr) = line_delimiter_deltas(prev_code);
        paren_depth += dp;
        bracket_depth += db;
        brace_depth += dbr;

        if brace_depth > 0 && is_section_or_top_block_header(prev_code) {
            return None;
        }

        let opened_enclosing = paren_depth > 0 || bracket_depth > 0 || brace_depth > 0;
        let prev_continues_into_cur = idx + 1 == line_idx && line_ends_with_continuation(prev_code);

        if opened_enclosing || prev_continues_into_cur {
            need_head = true;
            paren_depth = 0;
            bracket_depth = 0;
            brace_depth = 0;
        }

        if need_head && paren_depth >= 0 && bracket_depth >= 0 && brace_depth >= 0 {
            if is_continuation_prefix(prev_code) {
                continue;
            }
            if let Some(tid) = extract_enclosing_track_head(prev_code) {
                return Some(tid);
            }
            if is_section_or_top_block_header(prev_code) {
                break;
            }
        }
    }
    None
}

fn extract_declared_track_identifier(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('#') {
        return None;
    }
    let stripped = trimmed
        .strip_prefix("let ")
        .or_else(|| trimmed.strip_prefix("synth "))
        .or_else(|| trimmed.strip_prefix("effect "))
        .or_else(|| trimmed.strip_prefix("sample "))
        .unwrap_or(trimmed)
        .trim_start();
    let ident: String = stripped
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if ident.is_empty() || NON_TRACK_KEYWORDS.contains(&ident.as_str()) {
        return None;
    }
    let rest = stripped[ident.len()..].trim_start();
    (rest.starts_with('=') && !rest.starts_with("==")).then_some(ident)
}

/// Returns `true` when replacing `source[start_byte..end_byte]` performs a destructive AST deletion.
///
/// Covers wiping the script, removing a declared track, or deleting a top-level
/// section/song/mix block that [`SessionRole::Jammer`] is barred from.
#[must_use]
pub fn is_destructive_ast_deletion(
    source: &str,
    start_byte: usize,
    end_byte: usize,
    replacement_text: &str,
) -> bool {
    if source.is_empty() {
        return false;
    }
    let clamped_start = clamp_floor_char_boundary(source, start_byte);
    let clamped_end = clamp_ceil_char_boundary(source, end_byte).max(clamped_start);
    if clamped_start == clamped_end {
        return false;
    }
    if clamped_start == 0
        && clamped_end >= source.trim_end().len()
        && replacement_text.trim().is_empty()
    {
        return true;
    }
    let line_start = source[..clamped_start].rfind('\n').map_or(0, |idx| idx + 1);
    let line_end = source[clamped_end..]
        .find('\n')
        .map_or(source.len(), |idx| clamped_end + idx);
    let Some(old_region) = source.get(line_start..line_end) else {
        return false;
    };
    let mut new_region = String::with_capacity(
        (clamped_start - line_start) + replacement_text.len() + (line_end - clamped_end),
    );
    new_region.push_str(&source[line_start..clamped_start]);
    new_region.push_str(replacement_text);
    new_region.push_str(&source[clamped_end..line_end]);

    let new_declared: Vec<String> = new_region
        .lines()
        .filter_map(extract_declared_track_identifier)
        .collect();
    for old_decl in old_region
        .lines()
        .filter_map(extract_declared_track_identifier)
    {
        if !new_declared
            .iter()
            .any(|cand| cand.eq_ignore_ascii_case(&old_decl))
        {
            return true;
        }
    }

    let is_structural_header = |line: &str| {
        let t = line.trim();
        t.starts_with('#')
            || t.starts_with("song ")
            || t.starts_with("song{")
            || t.starts_with("mix ")
            || t.starts_with("mix{")
    };
    let old_headers: usize = old_region
        .lines()
        .filter(|l| is_structural_header(l))
        .count();
    let new_headers: usize = new_region
        .lines()
        .filter(|l| is_structural_header(l))
        .count();
    old_headers > new_headers
}

/// Infers all distinct track identifiers touched by `[start_byte..end_byte]` in `source`.
///
/// Covers direct track lines, `mix { ... }` / `song { ... }` rows, `// role_lock:` comments,
/// and enclosing multi-line declarations or method chains.
#[must_use]
pub fn infer_track_ids_for_span(source: &str, start_byte: usize, end_byte: usize) -> Vec<String> {
    if source.is_empty() {
        return Vec::new();
    }
    let clamped_start = clamp_floor_char_boundary(source, start_byte);
    let clamped_end = clamp_ceil_char_boundary(source, end_byte).max(clamped_start);
    let line_start = source[..clamped_start].rfind('\n').map_or(0, |idx| idx + 1);
    let line_end = source[clamped_end..]
        .find('\n')
        .map_or(source.len(), |idx| clamped_end + idx);
    let Some(region) = source.get(line_start..line_end) else {
        return Vec::new();
    };
    let all_lines: Vec<&str> = source.lines().collect();
    let first_line_idx = source[..line_start].bytes().filter(|&b| b == b'\n').count();
    let spanned_count = region.lines().count().max(1);
    let mut touched = Vec::new();
    for offset in 0..spanned_count {
        let line_idx = first_line_idx + offset;
        let Some(&line) = all_lines.get(line_idx) else {
            break;
        };
        for ident in extract_line_track_identifiers(line) {
            push_unique_ci(&mut touched, ident);
        }
        if is_inside_mix_or_song_block(&all_lines, line_idx)
            && let Some((ident, after)) = extract_leading_non_keyword_ident(line)
            && !after.trim().is_empty()
        {
            push_unique_ci(&mut touched, ident);
        }
        if let Some(enclosing) = infer_enclosing_track_for_line(&all_lines, line_idx) {
            push_unique_ci(&mut touched, enclosing);
        }
    }
    touched
}

/// Infers the first target track identifier touched by a byte span `[start_byte..end_byte]` in `source`.
#[must_use]
pub fn infer_track_id_for_span(source: &str, start_byte: usize, end_byte: usize) -> Option<String> {
    infer_track_ids_for_span(source, start_byte, end_byte)
        .into_iter()
        .next()
}

/// Infers the owning lane/track identifier from a workspace `relative_path` (`"tracks/<lane>.tona"` -> `"<lane>"`, `M13.7`).
#[must_use]
pub fn infer_lane_from_relative_path(relative_path: &str) -> Option<String> {
    let lane = relative_path
        .trim()
        .strip_prefix("tracks/")?
        .strip_suffix(".tona")?
        .trim();
    (!lane.is_empty()).then(|| String::from(lane))
}

fn lookup_track_lock_ci<'a>(
    track_locks: &'a BTreeMap<String, String>,
    tid: &str,
) -> Option<&'a str> {
    if let Some(owner) = track_locks.get(tid) {
        return Some(owner.as_str());
    }
    let slug = crate::lens::workspace::sanitize_track_ident(tid);
    track_locks
        .iter()
        .find(|(k, _)| {
            k.eq_ignore_ascii_case(tid)
                || crate::lens::workspace::sanitize_track_ident(k).eq_ignore_ascii_case(&slug)
        })
        .map(|(_, owner)| owner.as_str())
}

/// Authorizes an incoming [`super::types::CollabIntentOp`] against role and track locks (`M8.5`, `M13.7`, `H1`).
///
/// Enforces caller [`SessionRole`], case-insensitive per-track `@user` locks, and in-source
/// `// role_lock:` directives across both the edited file and the session source.
///
/// # Errors
/// Returns a [`super::types::SessionRejectReason`] and message if the operation is forbidden or locked.
pub fn authorize_session_op(
    author: &str,
    role: SessionRole,
    op: &super::types::CollabIntentOp,
    source: &str,
    track_locks: &BTreeMap<String, String>,
) -> Result<(), (super::types::SessionRejectReason, String)> {
    authorize_session_op_with_session_source(author, role, op, source, source, track_locks)
}

pub(crate) fn authorize_session_op_with_session_source(
    author: &str,
    role: SessionRole,
    op: &super::types::CollabIntentOp,
    source: &str,
    session_source: &str,
    track_locks: &BTreeMap<String, String>,
) -> Result<(), (super::types::SessionRejectReason, String)> {
    use super::types::{CollabIntentOp, SessionRejectReason};
    use crate::lens::workspace::{parse_track_role_locks, track_role_lock_for};
    if role.is_viewer() || matches!(role, SessionRole::CommentOnly) {
        if matches!(op, CollabIntentOp::SetTrackSolo { .. }) {
            return Ok(());
        }
        return Err((
            SessionRejectReason::PermissionDenied,
            format!(
                "Peer '{author}' with role {role:?} is read-only and may only use local Independent Audition"
            ),
        ));
    }
    let file_role_locks = parse_track_role_locks(source);
    let session_role_locks = if session_source == source {
        Vec::new()
    } else {
        parse_track_role_locks(session_source)
    };
    let check_lock = |tid: &str| -> Result<(), (SessionRejectReason, String)> {
        if let Some(lock_owner) = lookup_track_lock_ci(track_locks, tid)
            && !peer_matches_lock_owner(lock_owner, author)
        {
            return Err((
                SessionRejectReason::TrackLockedByPeer {
                    track_id: tid.to_string(),
                    owner: String::from(lock_owner),
                },
                format!("Track '{tid}' is locked by '{lock_owner}'"),
            ));
        }
        if let Some(role_raw) = track_role_lock_for(&file_role_locks, tid)
            .or_else(|| track_role_lock_for(&session_role_locks, tid))
        {
            let lock_owner = role_raw.trim();
            if !lock_owner.is_empty()
                && !lock_owner.eq_ignore_ascii_case(ROLE_LOCK_ANYONE)
                && !lock_owner.eq_ignore_ascii_case(ROLE_LOCK_UNLOCKED)
                && !lock_owner.eq_ignore_ascii_case(ROLE_LOCK_NONE)
                && (lock_owner.eq_ignore_ascii_case(ROLE_LOCK_LOCKED)
                    || !peer_matches_lock_owner(lock_owner, author))
            {
                return Err((
                    SessionRejectReason::TrackLockedByPeer {
                        track_id: tid.to_string(),
                        owner: String::from(lock_owner),
                    },
                    format!("Track '{tid}' is locked by '{lock_owner}'"),
                ));
            }
        }
        Ok(())
    };
    match op {
        CollabIntentOp::SetTrackSolo { .. } | CollabIntentOp::LaunchScene { .. } => Ok(()),
        CollabIntentOp::SetPeerRole { target_peer_id, .. } => {
            if !role.can_manage_roles_and_delete_tracks() {
                return Err((
                    SessionRejectReason::PermissionDenied,
                    format!("Peer '{author}' ({role:?}) cannot change role for '{target_peer_id}'"),
                ));
            }
            Ok(())
        }
        CollabIntentOp::DeleteTrack { track_id } => {
            if !role.can_manage_roles_and_delete_tracks() {
                return Err((
                    SessionRejectReason::PermissionDenied,
                    format!("Peer '{author}' ({role:?}) cannot delete track '{track_id}'"),
                ));
            }
            if !role.is_producer() {
                check_lock(track_id)?;
            }
            Ok(())
        }
        CollabIntentOp::SetTrackLock { track_id, owner } => {
            if let Some(target_owner) = owner
                && normalize_peer_handle(target_owner).is_empty()
            {
                return Err((
                    SessionRejectReason::InvalidOperation {
                        details: String::from("Track lock owner cannot be empty"),
                    },
                    String::from("Track lock owner cannot be empty"),
                ));
            }
            if role.is_producer() {
                return Ok(());
            }
            check_lock(track_id)?;
            if let Some(target_owner) = owner
                && !peer_matches_lock_owner(target_owner, author)
            {
                return Err((
                    SessionRejectReason::PermissionDenied,
                    format!("Jammer '{author}' cannot lock track '{track_id}' to '{target_owner}'"),
                ));
            }
            Ok(())
        }
        CollabIntentOp::AddTrack { track_id, .. }
        | CollabIntentOp::SetDeviceParam { track_id, .. }
        | CollabIntentOp::EditClip { track_id, .. }
        | CollabIntentOp::SetStep { track_id, .. }
        | CollabIntentOp::SetMixRow { track_id, .. } => check_lock(track_id),
        CollabIntentOp::EditCodeSpan {
            patch,
            target_track_id,
        } => {
            if role.is_jammer()
                && is_destructive_ast_deletion(
                    source,
                    patch.start_byte,
                    patch.end_byte,
                    &patch.replacement_text,
                )
            {
                return Err((
                    SessionRejectReason::PermissionDenied,
                    format!("Peer '{author}' ({role:?}) cannot perform destructive AST deletion"),
                ));
            }
            super::role_locks::check_role_lock_directive_mutation(
                &super::role_locks::RoleLockMutationCheck {
                    author,
                    caller_role: Some(role),
                    session_has_registered_roles: true,
                    old_file_source: source,
                    session_source,
                    start_byte: patch.start_byte,
                    end_byte: patch.end_byte,
                    replacement_text: &patch.replacement_text,
                    track_locks,
                },
            )?;
            let only_role_lock_edit = super::role_locks::is_updating_or_clearing_role_lock(
                source,
                patch.start_byte,
                patch.end_byte,
                &patch.replacement_text,
            );
            if !only_role_lock_edit {
                if let Some(tid) = target_track_id {
                    check_lock(tid)?;
                }
                if let Some(lane_id) = infer_lane_from_relative_path(&patch.relative_path) {
                    check_lock(&lane_id)?;
                }
                for track_id in infer_track_ids_for_span(source, patch.start_byte, patch.end_byte) {
                    check_lock(&track_id)?;
                }
            }
            Ok(())
        }
    }
}

/// Room-level policy governing when `@Agent` executes on chat or comment mentions (`Track AP.2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRoomPolicy {
    AutoDraftOnProducerMention,
    ManualExplicitOnly,
    Disabled,
}

/// HMAC-SHA256 signed capability token encoding a recipient's [`SessionRole`] and expiration (`Track AP.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityToken {
    pub session_hash: String,
    pub role: SessionRole,
    pub expires_unix_s: u64,
    pub signature_hex: String,
}

impl CapabilityToken {
    #[must_use]
    pub fn mint(
        owner_secret: &[u8],
        session_hash: &str,
        role: SessionRole,
        expires_unix_s: u64,
    ) -> Self {
        let message = format!("{session_hash}:{}:{expires_unix_s}", role as u8);
        let signature_hex = compute_hmac_sha256_hex(owner_secret, message.as_bytes());
        Self {
            session_hash: String::from(session_hash),
            role,
            expires_unix_s,
            signature_hex,
        }
    }

    /// Verifies the HMAC-SHA256 signature and expiration timestamp of this token.
    ///
    /// # Errors
    ///
    /// Returns an error string if the token is expired or the HMAC signature does not match.
    pub fn verify(&self, owner_secret: &[u8], now_unix_s: u64) -> Result<SessionRole, String> {
        if now_unix_s > self.expires_unix_s {
            return Err(format!(
                "CapabilityToken expired at {} (now={now_unix_s})",
                self.expires_unix_s
            ));
        }
        let message = format!(
            "{}:{}:{}",
            self.session_hash, self.role as u8, self.expires_unix_s
        );
        let expected_hex = compute_hmac_sha256_hex(owner_secret, message.as_bytes());
        let is_valid: bool = self
            .signature_hex
            .as_bytes()
            .ct_eq(expected_hex.as_bytes())
            .into();
        if !is_valid {
            return Err(String::from(
                "Invalid CapabilityToken HMAC-SHA256 signature",
            ));
        }
        Ok(self.role)
    }
}

/// Coordinates 100% offline-first local `jj` editing and automatic 3-way `jj` rebase convergence (`Track AP.1`).
#[derive(Debug, Clone)]
pub struct OfflineSyncCoordinator {
    pub local_repo: TonaJjRepo,
    pub base_sync_commit_id: JjCommitId,
    pub backend_mode: StudioBackendMode,
    pub server_url: String,
}

impl OfflineSyncCoordinator {
    #[must_use]
    pub fn new(
        local_repo: TonaJjRepo,
        backend_mode: StudioBackendMode,
        server_url: String,
    ) -> Self {
        let base_sync_commit_id = local_repo.wc_commit_id.clone();
        Self {
            local_repo,
            base_sync_commit_id,
            backend_mode,
            server_url,
        }
    }

    pub fn apply_local_edit(
        &mut self,
        file_path: &str,
        new_content: String,
        description: &str,
        timestamp_ms: u64,
    ) -> JjCommitId {
        self.local_repo
            .snapshot_working_copy(file_path, new_content, description, timestamp_ms)
    }

    /// Switches to [`StudioBackendMode::CustomRemoteServer`], imports remote commits, and runs a 3-way `jj` merge.
    ///
    /// # Errors
    ///
    /// Returns an error string if the 3-way merge fails.
    pub fn reconnect_and_sync_with_remote(
        &mut self,
        remote_repo: &TonaJjRepo,
        timestamp_ms: u64,
    ) -> Result<JjCommitId, String> {
        self.backend_mode = StudioBackendMode::CustomRemoteServer;
        self.local_repo.import_commits_from(remote_repo);
        let local_head = self.local_repo.wc_commit_id.clone();
        let remote_head = remote_repo.wc_commit_id.clone();
        let base_id = self.base_sync_commit_id.clone();
        let merged_id =
            self.local_repo
                .merge_commits(&base_id, &local_head, &remote_head, timestamp_ms)?;
        self.base_sync_commit_id = merged_id.clone();
        Ok(merged_id)
    }
}

/// Enforces [`SessionRole`] capability permissions and the strict `@Agent` non-execution guard (`Track AP.2`).
#[derive(Debug, Clone)]
pub struct RoleEnforcedCollabGateway {
    pub session_hash: String,
    pub owner_secret: Vec<u8>,
    pub workspace: TonaWorkspace,
    pub jj_repo: TonaJjRepo,
    pub comments: BTreeMap<String, CommentThread>,
    pub agent_policy: AgentRoomPolicy,
    pub total_agent_invocations: usize,
    pub sample_rate: f32,
}

impl RoleEnforcedCollabGateway {
    #[must_use]
    pub const fn new(
        session_hash: String,
        owner_secret: Vec<u8>,
        workspace: TonaWorkspace,
        jj_repo: TonaJjRepo,
        agent_policy: AgentRoomPolicy,
    ) -> Self {
        Self {
            session_hash,
            owner_secret,
            workspace,
            jj_repo,
            comments: BTreeMap::new(),
            agent_policy,
            total_agent_invocations: 0,
            sample_rate: DEFAULT_GATEWAY_SAMPLE_RATE,
        }
    }

    /// Applies a role-checked AST/track source edit (`Producer` or `Owner` required).
    /// # Errors
    /// Returns `PermissionDenied` if `token` is invalid or `role < SessionRole::Producer`.
    pub fn apply_role_checked_edit(
        &mut self,
        token: &CapabilityToken,
        now_unix_s: u64,
        track_id: &str,
        new_source: &str,
        description: &str,
    ) -> Result<JjCommitId, String> {
        let role = self.verify_session_token(token, now_unix_s)?;
        if !role.can_write_ast() {
            return Err(format!("PermissionDenied: role {role:?} cannot edit AST"));
        }
        if role.is_jammer()
            && let Some(old_src) = self.workspace.get_track_source(track_id)
            && is_destructive_ast_deletion(old_src, 0, old_src.len(), new_source)
        {
            return Err(format!(
                "PermissionDenied: role {role:?} cannot perform destructive AST deletion on '{track_id}'"
            ));
        }
        self.workspace.set_track_source(track_id, new_source);
        let rel_path = format!("tracks/{track_id}.tona");
        Ok(self.jj_repo.snapshot_working_copy(
            &rel_path,
            String::from(new_source),
            description,
            now_unix_s.saturating_mul(1000),
        ))
    }

    /// Posts a role-checked comment pin while strictly enforcing `@Agent` non-execution for `CommentOnly` reviewers.
    /// # Errors
    /// Returns an error string if `token` is invalid or `role == SessionRole::ReadOnlyViewer`.
    pub fn post_role_checked_comment_pin(
        &mut self,
        token: &CapabilityToken,
        now_unix_s: u64,
        mut thread: CommentThread,
    ) -> Result<(CommentThread, Option<AgentAuditionProposal>), String> {
        let role = self.verify_session_token(token, now_unix_s)?;
        if !role.can_post_comment() {
            return Err(String::from(
                "PermissionDenied: ReadOnlyViewer cannot post comment pins",
            ));
        }
        let preview_src = self.resolve_thread_track_source(&thread);
        if thread.preview_pcm.is_empty()
            && let Err(e) = thread.render_warm_1bar_preview(&preview_src, self.sample_rate)
        {
            eprintln!("collab preview: {e}");
        }
        let mentions_agent = thread.messages.iter().any(|m| {
            m.mentioned_peer_ids.iter().any(|id| {
                id.eq_ignore_ascii_case("agent") || id.eq_ignore_ascii_case("co-producer")
            }) || m.content_markdown.to_ascii_lowercase().contains("@agent")
        });
        let mut proposal = None;
        if mentions_agent {
            if role.can_auto_trigger_agent(self.agent_policy) {
                let generated =
                    handle_agent_comment_mention(&mut thread, &self.workspace, self.sample_rate)?;
                self.total_agent_invocations = self.total_agent_invocations.saturating_add(1);
                proposal = Some(generated);
            } else {
                thread.awaiting_producer_agent_approval = true;
            }
        }
        self.comments.insert(thread.id.clone(), thread.clone());
        Ok((thread, proposal))
    }

    /// Explicitly approves and runs a pending `@Agent` request on `thread_id` (`Producer` or `Owner` required).
    /// # Errors
    /// Returns an error string if the caller lacks `Producer`/`Owner` permissions or the thread is missing.
    pub fn approve_reviewer_agent_request(
        &mut self,
        approver_token: &CapabilityToken,
        now_unix_s: u64,
        thread_id: &str,
    ) -> Result<AgentAuditionProposal, String> {
        let role = self.verify_session_token(approver_token, now_unix_s)?;
        if !role.can_write_ast() {
            return Err(format!(
                "PermissionDenied: role {role:?} cannot approve @Agent requests"
            ));
        }
        let thread = self
            .comments
            .get_mut(thread_id)
            .ok_or_else(|| format!("Comment thread '{thread_id}' not found"))?;
        let proposal = handle_agent_comment_mention(thread, &self.workspace, self.sample_rate)?;
        self.total_agent_invocations = self.total_agent_invocations.saturating_add(1);
        Ok(proposal)
    }

    /// Forks the project for any verified participant and promotes the caller to [`SessionRole::Owner`].
    /// # Errors
    /// Returns an error string if `viewer_token` is invalid or expired.
    pub fn fork_for_viewer(
        &self,
        viewer_token: &CapabilityToken,
        now_unix_s: u64,
        new_peer_id: &str,
        new_author_name: &str,
        new_owner_secret: Vec<u8>,
    ) -> Result<(Self, CapabilityToken), String> {
        let _claims = self.verify_session_token(viewer_token, now_unix_s)?;
        let forked_repo = self.jj_repo.fork_project(
            new_peer_id,
            new_author_name,
            &self.session_hash,
            now_unix_s.saturating_mul(1000),
        );
        let fork_session_hash = format!("fork_{}_{}", self.session_hash, new_peer_id);
        let owner_token = CapabilityToken::mint(
            &new_owner_secret,
            &fork_session_hash,
            SessionRole::Owner,
            viewer_token.expires_unix_s,
        );
        let forked_gateway = Self::new(
            fork_session_hash,
            new_owner_secret,
            self.workspace.clone(),
            forked_repo,
            self.agent_policy,
        );
        Ok((forked_gateway, owner_token))
    }

    fn verify_session_token(
        &self,
        token: &CapabilityToken,
        now_unix_s: u64,
    ) -> Result<SessionRole, String> {
        if token.session_hash != self.session_hash {
            return Err(format!(
                "Session hash mismatch ('{}' != '{}')",
                token.session_hash, self.session_hash
            ));
        }
        token.verify(&self.owner_secret, now_unix_s)
    }

    fn resolve_thread_track_source(&self, thread: &CommentThread) -> String {
        let tid = match &thread.anchor {
            CommentAnchor::Timeline { track_id, .. } => track_id.as_deref(),
            CommentAnchor::Device { track_id, .. } => Some(track_id.as_str()),
            CommentAnchor::CodeSpan {
                relative_file_path, ..
            } => Some(relative_file_path.as_str()),
        };
        if let Some(id) = tid
            && let Some(src) = self.workspace.get_track_source(id)
        {
            return format!(
                "bpm: {}\nroot: {}\nscale: #{}\n\n{src}",
                self.workspace.manifest.metadata.bpm,
                self.workspace.manifest.metadata.root_key,
                self.workspace.manifest.metadata.scale
            );
        }
        self.workspace.master_source.clone()
    }
}

/// Computes RFC 2104 HMAC-SHA256 (`H((K ^ opad) || H((K ^ ipad) || msg))`) as lowercase hex.
#[must_use]
pub fn compute_hmac_sha256_hex(secret: &[u8], message: &[u8]) -> String {
    let mut key_block = [0u8; HMAC_SHA256_BLOCK_SIZE];
    if secret.len() > HMAC_SHA256_BLOCK_SIZE {
        let hashed_key = Sha256::digest(secret);
        key_block[..32].copy_from_slice(&hashed_key);
    } else {
        key_block[..secret.len()].copy_from_slice(secret);
    }
    let mut ipad = [HMAC_IPAD_BYTE; HMAC_SHA256_BLOCK_SIZE];
    let mut opad = [HMAC_OPAD_BYTE; HMAC_SHA256_BLOCK_SIZE];
    for i in 0..HMAC_SHA256_BLOCK_SIZE {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(message);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_digest);
    compute_sha256_bytes_hex(&outer.finalize())
}

#[cfg(test)]
mod tests;
