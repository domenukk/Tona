//! Track `// role_lock:` and `SessionActor` lock enforcement for collaborative surgical edits.

use alloc::collections::BTreeMap;

use super::{
    ActiveCollabSession, CollabServerEvent, SessionRejectReason, SessionRole, SurgicalSpanEditOp,
    clamp_ceil_char_boundary, clamp_floor_char_boundary, infer_lane_from_relative_path,
    infer_track_ids_for_span, normalize_peer_handle, rbac_and_offline::peer_matches_lock_owner,
};
use crate::lens::workspace::{parse_track_role_locks, sanitize_track_ident, track_role_lock_for};

const ROLE_ANYONE: &str = "anyone";
const ROLE_UNLOCKED: &str = "unlocked";
const ROLE_NONE: &str = "none";
const ROLE_LOCKED: &str = "locked";

fn is_active_role_lock_value(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty()
        && !trimmed.eq_ignore_ascii_case(ROLE_ANYONE)
        && !trimmed.eq_ignore_ascii_case(ROLE_UNLOCKED)
        && !trimmed.eq_ignore_ascii_case(ROLE_NONE)
}

fn is_role_lock_comment_line(line: &str) -> bool {
    line.trim_start()
        .strip_prefix("//")
        .is_some_and(|rest| rest.trim_start().starts_with("role_lock:"))
}

fn extract_role_lock_line_parts(line: &str) -> Option<(String, Option<String>)> {
    let after = line.trim_start().strip_prefix("//")?;
    let rest = after.trim_start().strip_prefix("role_lock:")?;
    let mut parts = rest.split_whitespace();
    let raw_tid = parts.next()?;
    let clean = raw_tid
        .trim()
        .trim_start_matches("tracks/")
        .trim_end_matches(".tona");
    if clean.is_empty() {
        return None;
    }
    let raw_role = parts.next().map(String::from);
    Some((String::from(clean), raw_role))
}

fn extract_role_lock_line_track_id(line: &str) -> Option<String> {
    extract_role_lock_line_parts(line).map(|(tid, _)| tid)
}

fn strip_role_lock_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        if !is_role_lock_comment_line(line) {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line.trim_end());
        }
    }
    out
}

pub fn is_updating_or_clearing_role_lock(
    old_file_source: &str,
    start_byte: usize,
    end_byte: usize,
    replacement_text: &str,
) -> bool {
    let start = clamp_floor_char_boundary(old_file_source, start_byte);
    let end = clamp_ceil_char_boundary(old_file_source, end_byte).max(start);
    let line_start = old_file_source[..start]
        .rfind('\n')
        .map_or(0, |idx| idx + 1);
    let line_end = old_file_source[end..]
        .find('\n')
        .map_or(old_file_source.len(), |idx| end + idx);
    let Some(old_line_slice) = old_file_source.get(line_start..line_end) else {
        return false;
    };
    let touches_role_lock = old_line_slice.lines().any(is_role_lock_comment_line)
        || replacement_text.lines().any(is_role_lock_comment_line);
    if !touches_role_lock {
        return false;
    }
    let Some(prefix) = old_file_source.get(..start) else {
        return false;
    };
    let Some(suffix) = old_file_source.get(end..) else {
        return false;
    };
    let mut candidate = String::with_capacity(prefix.len() + replacement_text.len() + suffix.len());
    candidate.push_str(prefix);
    candidate.push_str(replacement_text);
    candidate.push_str(suffix);
    strip_role_lock_lines(old_file_source) == strip_role_lock_lines(&candidate)
}

/// Parameters for validating `// role_lock:` directive introductions, edits, or removals.
pub struct RoleLockMutationCheck<'a> {
    pub author: &'a str,
    pub caller_role: Option<SessionRole>,
    pub session_has_registered_roles: bool,
    pub old_file_source: &'a str,
    pub session_source: &'a str,
    pub start_byte: usize,
    pub end_byte: usize,
    pub replacement_text: &'a str,
    pub track_locks: &'a BTreeMap<String, String>,
}

fn lookup_map_lock_ci<'a>(track_locks: &'a BTreeMap<String, String>, tid: &str) -> Option<&'a str> {
    if let Some(owner) = track_locks.get(tid) {
        return Some(owner.as_str());
    }
    let slug = sanitize_track_ident(tid);
    track_locks
        .iter()
        .find(|(k, _)| {
            k.eq_ignore_ascii_case(tid) || sanitize_track_ident(k).eq_ignore_ascii_case(&slug)
        })
        .map(|(_, owner)| owner.as_str())
}

/// Validates that an edit does not introduce, modify, weaken, or remove any `// role_lock:`
/// directive for a track locked by another peer or `locked` (unless authorized).
pub fn check_role_lock_directive_mutation(
    ctx: &RoleLockMutationCheck<'_>,
) -> Result<(), (SessionRejectReason, String)> {
    let start = clamp_floor_char_boundary(ctx.old_file_source, ctx.start_byte);
    let end = clamp_ceil_char_boundary(ctx.old_file_source, ctx.end_byte).max(start);
    let line_start = ctx.old_file_source[..start]
        .rfind('\n')
        .map_or(0, |idx| idx + 1);
    let line_end = ctx.old_file_source[end..]
        .find('\n')
        .map_or(ctx.old_file_source.len(), |idx| end + idx);
    let old_line_slice = ctx.old_file_source.get(line_start..line_end).unwrap_or("");
    let prefix = ctx.old_file_source.get(..start).unwrap_or("");
    let suffix = ctx.old_file_source.get(end..).unwrap_or("");
    let mut candidate =
        String::with_capacity(prefix.len() + ctx.replacement_text.len() + suffix.len());
    candidate.push_str(prefix);
    candidate.push_str(ctx.replacement_text);
    candidate.push_str(suffix);

    let old_file_locks = parse_track_role_locks(ctx.old_file_source);
    let session_locks = if ctx.session_source == ctx.old_file_source {
        Vec::new()
    } else {
        parse_track_role_locks(ctx.session_source)
    };
    let new_file_locks = parse_track_role_locks(&candidate);

    let mut inspected_tracks: Vec<String> = Vec::new();
    for d in old_file_locks
        .iter()
        .chain(session_locks.iter())
        .chain(new_file_locks.iter())
    {
        push_unique_track(&mut inspected_tracks, d.track_id.clone());
    }
    for line in old_line_slice.lines().chain(ctx.replacement_text.lines()) {
        if let Some((tid, raw_role)) = extract_role_lock_line_parts(line) {
            if let Some(ref role_str) = raw_role
                && ctx.replacement_text.lines().any(|rl| rl == line)
                && is_active_role_lock_value(role_str)
                && !role_str.eq_ignore_ascii_case(ROLE_LOCKED)
                && normalize_peer_handle(role_str).is_empty()
            {
                return Err((
                    SessionRejectReason::InvalidOperation {
                        details: format!("Invalid empty role_lock owner for track '{tid}'"),
                    },
                    format!("Invalid empty role_lock owner for track '{tid}'"),
                ));
            }
            push_unique_track(&mut inspected_tracks, tid);
        }
    }

    let only_role_lock_edit =
        is_updating_or_clearing_role_lock(ctx.old_file_source, start, end, ctx.replacement_text);
    let is_owner = ctx.caller_role == Some(SessionRole::Owner);

    for tid in &inspected_tracks {
        let old_file_val = track_role_lock_for(&old_file_locks, tid).map(str::trim);
        let new_file_val = track_role_lock_for(&new_file_locks, tid).map(str::trim);
        let old_eff =
            old_file_val.or_else(|| track_role_lock_for(&session_locks, tid).map(str::trim));
        let repl_mentions = ctx.replacement_text.lines().any(|l| {
            extract_role_lock_line_track_id(l).is_some_and(|t| t.eq_ignore_ascii_case(tid))
        });
        let old_slice_mentions = old_line_slice.lines().any(|l| {
            extract_role_lock_line_track_id(l).is_some_and(|t| t.eq_ignore_ascii_case(tid))
        });
        let directive_changed =
            repl_mentions || old_slice_mentions || (old_file_val != new_file_val);
        if !directive_changed {
            continue;
        }
        if let Some(lock_owner) = lookup_map_lock_ci(ctx.track_locks, tid)
            && !peer_matches_lock_owner(lock_owner, ctx.author)
            && !is_owner
        {
            return Err((
                SessionRejectReason::TrackLockedByPeer {
                    track_id: tid.clone(),
                    owner: String::from(lock_owner),
                },
                format!("Track '{tid}' is locked by '{lock_owner}'"),
            ));
        }
        if let Some(old_role) = old_eff
            && is_active_role_lock_value(old_role)
        {
            if old_role.eq_ignore_ascii_case(ROLE_LOCKED) {
                let can_mutate_locked = only_role_lock_edit
                    && (is_owner
                        || (ctx.caller_role.is_none() && !ctx.session_has_registered_roles));
                if !can_mutate_locked {
                    return Err((
                        SessionRejectReason::TrackLockedByPeer {
                            track_id: tid.clone(),
                            owner: String::from(old_role),
                        },
                        format!("Track '{tid}' is locked ('{old_role}')"),
                    ));
                }
            } else if !peer_matches_lock_owner(old_role, ctx.author) && !is_owner {
                return Err((
                    SessionRejectReason::TrackLockedByPeer {
                        track_id: tid.clone(),
                        owner: String::from(old_role),
                    },
                    format!("Track '{tid}' is locked by '{old_role}'"),
                ));
            }
        }
    }
    Ok(())
}

fn push_unique_track(out: &mut Vec<String>, candidate: String) {
    if !candidate.is_empty()
        && !out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&candidate))
    {
        out.push(candidate);
    }
}

fn infer_tracks_from_span_lines(
    session: &ActiveCollabSession,
    old_file_source: &str,
    start_byte: usize,
    end_byte: usize,
    known_role_lock_tracks: &[String],
) -> Vec<String> {
    if old_file_source.is_empty() {
        return Vec::new();
    }
    let start = clamp_floor_char_boundary(old_file_source, start_byte);
    let end = clamp_ceil_char_boundary(old_file_source, end_byte).max(start);
    let line_start = old_file_source[..start]
        .rfind('\n')
        .map_or(0, |idx| idx + 1);
    let line_end = old_file_source[end..]
        .find('\n')
        .map_or(old_file_source.len(), |idx| end + idx);
    let Some(span_lines) = old_file_source.get(line_start..line_end) else {
        return Vec::new();
    };

    let all_lines: Vec<&str> = old_file_source.lines().collect();
    let first_line_idx = old_file_source[..line_start]
        .bytes()
        .filter(|&b| b == b'\n')
        .count();
    let spanned_count = span_lines.lines().count().max(1);
    let is_known_track_ident = |ident: &str| -> bool {
        session
            .lens
            .instruments
            .iter()
            .any(|inst| inst.instrument_id.eq_ignore_ascii_case(ident))
            || session
                .track_locks
                .keys()
                .any(|k| k.eq_ignore_ascii_case(ident))
            || known_role_lock_tracks
                .iter()
                .any(|k| k.eq_ignore_ascii_case(ident))
    };

    let mut touched = Vec::new();
    for offset in 0..spanned_count {
        let line_idx = first_line_idx + offset;
        let Some(&line) = all_lines.get(line_idx) else {
            break;
        };
        if let Some(tid) = extract_role_lock_line_track_id(line) {
            push_unique_track(&mut touched, tid);
            continue;
        }
        if let Some(enclosing) =
            super::rbac_and_offline::infer_enclosing_track_for_line(&all_lines, line_idx)
            && is_known_track_ident(&enclosing)
        {
            push_unique_track(&mut touched, enclosing);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        let mut inspect_segment = |seg: &str| {
            let s = seg.trim();
            if s.is_empty() || s.starts_with("//") || s.starts_with('#') {
                return;
            }
            let ident: String = s
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if ident.is_empty() {
                return;
            }
            let rest = s[ident.len()..].trim_start();
            if is_known_track_ident(&ident) && !rest.is_empty() {
                push_unique_track(&mut touched, ident);
            }
        };
        inspect_segment(trimmed);
        if let Some(open_idx) = trimmed.find('{') {
            let after = &trimmed[open_idx + 1..];
            let inner = after
                .rfind('}')
                .map_or(after, |close_idx| &after[..close_idx]);
            for part in inner.split(';') {
                inspect_segment(part);
            }
        }
    }
    touched
}

fn lookup_session_track_lock<'a>(
    session: &'a ActiveCollabSession,
    track_id: &str,
) -> Option<&'a str> {
    lookup_map_lock_ci(&session.track_locks, track_id)
}

fn dag_lineage_after(
    dag: &super::MultiFileRevisionDag,
    base_rev: u64,
    target_rev: u64,
) -> Vec<u64> {
    if base_rev >= target_rev {
        return Vec::new();
    }
    let mut chain = Vec::new();
    let mut cur = Some(target_rev);
    while let Some(id) = cur {
        if id <= base_rev {
            break;
        }
        chain.push(id);
        cur = dag.nodes.get(&id).and_then(|n| n.parent_rev_id);
    }
    chain.reverse();
    chain
}

/// Computes the post-OT rebased byte span `(rebased_start, rebased_end)` of a
/// [`super::MultiFileSurgicalEdit`] against `session.revision_dag` before applying it.
#[must_use]
pub fn compute_rebased_span_for_multi_file_edit(
    session: &ActiveCollabSession,
    edit: &super::MultiFileSurgicalEdit,
) -> (usize, usize) {
    let rel_path = if edit.relative_file_path.trim().is_empty() {
        "main.tona"
    } else {
        edit.relative_file_path.trim()
    };
    let old_file_source = session.files.get(rel_path).map_or_else(
        || {
            if rel_path == "main.tona" {
                session.source.as_str()
            } else {
                ""
            }
        },
        String::as_str,
    );
    let mut start_byte = edit.start_byte;
    let mut end_byte = edit.end_byte;
    let intervening_revs = dag_lineage_after(
        &session.revision_dag,
        edit.base_revision,
        session.revision_dag.head_rev_id,
    );
    for rev_id in intervening_revs {
        let Some(prior_node) = session.revision_dag.nodes.get(&rev_id) else {
            continue;
        };
        let Some(ref prior_edit) = prior_node.applied_edit else {
            continue;
        };
        if prior_edit.relative_file_path != edit.relative_file_path {
            continue;
        }
        let prior_start = prior_edit.start_byte;
        let prior_old_end = prior_edit.end_byte;
        let prior_new_len = prior_edit.replacement_text.len();
        let prior_new_end = prior_start + prior_new_len;
        let delta = prior_new_len as isize - (prior_old_end.saturating_sub(prior_start)) as isize;
        if start_byte >= prior_old_end {
            start_byte = (start_byte as isize + delta).max(0) as usize;
            end_byte = (end_byte as isize + delta).max(0) as usize;
        } else if end_byte > prior_start {
            let incoming_wins = (edit.timestamp_us, &edit.peer_id)
                >= (prior_edit.timestamp_us, &prior_edit.peer_id);
            if incoming_wins {
                start_byte = prior_start;
                end_byte = prior_new_end;
            }
        }
    }
    let rebased_start = clamp_floor_char_boundary(old_file_source, start_byte);
    let rebased_end = clamp_ceil_char_boundary(old_file_source, end_byte).max(rebased_start);
    (rebased_start, rebased_end)
}

/// Checks track locks for a [`super::MultiFileSurgicalEdit`] against `session`'s active locks and
/// in-source `// role_lock:` directives using the POST-OT rebased byte span (`H1`).
#[must_use]
pub(super) fn check_multi_file_edit_track_lock(
    session: &ActiveCollabSession,
    edit: &super::MultiFileSurgicalEdit,
    caller_role: Option<SessionRole>,
) -> Option<CollabServerEvent> {
    let rel_path = if edit.relative_file_path.trim().is_empty() {
        "main.tona"
    } else {
        edit.relative_file_path.trim()
    };
    let old_file_source = session.files.get(rel_path).cloned().unwrap_or_else(|| {
        if rel_path == "main.tona" {
            session.source.clone()
        } else {
            String::new()
        }
    });
    let (rebased_start, rebased_end) = compute_rebased_span_for_multi_file_edit(session, edit);
    let check_op = SurgicalSpanEditOp::for_file(
        &edit.peer_id,
        edit.base_revision,
        rel_path,
        rebased_start,
        rebased_end,
        &edit.replacement_text,
        "multi_file_edit",
    );
    check_surgical_edit_track_lock(&SurgicalLockCheck {
        session,
        rel_path,
        old_file_source: &old_file_source,
        op: &check_op,
        rebased_start,
        rebased_end,
        clean_desc: "multi_file_edit",
        caller_role,
    })
}

struct LaneLockCheckContext<'a> {
    session: &'a ActiveCollabSession,
    file_locks: &'a [crate::lens::workspace::TrackRoleLockDirective],
    session_locks: &'a [crate::lens::workspace::TrackRoleLockDirective],
    peer_id: &'a str,
    caller_role: Option<SessionRole>,
    updating_only_role_lock: bool,
    clean_desc: &'a str,
}

fn check_lanes_against_locks(
    ctx: &LaneLockCheckContext<'_>,
    touched_lanes: &[String],
) -> Option<CollabServerEvent> {
    let is_owner = ctx.caller_role == Some(SessionRole::Owner);
    for target_lane in touched_lanes {
        if let Some(lock_owner) = lookup_session_track_lock(ctx.session, target_lane)
            && !peer_matches_lock_owner(lock_owner, ctx.peer_id)
        {
            return Some(CollabServerEvent::Reject {
                op_id: String::from(ctx.clean_desc),
                reason: SessionRejectReason::TrackLockedByPeer {
                    track_id: target_lane.clone(),
                    owner: String::from(lock_owner),
                },
                message: format!("Track '{target_lane}' is locked by '{lock_owner}'"),
            });
        }

        let Some(role_raw) = track_role_lock_for(ctx.file_locks, target_lane)
            .or_else(|| track_role_lock_for(ctx.session_locks, target_lane))
        else {
            continue;
        };
        let role = role_raw.trim();

        if !is_active_role_lock_value(role) {
            continue;
        }

        if role.eq_ignore_ascii_case(ROLE_LOCKED) {
            let can_update = ctx.updating_only_role_lock
                && (is_owner || (ctx.caller_role.is_none() && ctx.session.peer_roles.is_empty()));
            if can_update {
                continue;
            }
            return Some(CollabServerEvent::Reject {
                op_id: String::from(ctx.clean_desc),
                reason: SessionRejectReason::TrackLockedByPeer {
                    track_id: target_lane.clone(),
                    owner: String::from(role),
                },
                message: format!("Track '{target_lane}' is locked ('{role}')"),
            });
        }

        if !(peer_matches_lock_owner(role, ctx.peer_id)
            || (ctx.updating_only_role_lock && is_owner))
        {
            return Some(CollabServerEvent::Reject {
                op_id: String::from(ctx.clean_desc),
                reason: SessionRejectReason::TrackLockedByPeer {
                    track_id: target_lane.clone(),
                    owner: String::from(role),
                },
                message: format!("Track '{target_lane}' is locked by '{role}'"),
            });
        }
    }
    None
}

/// Parameter bundle for [`check_surgical_edit_track_lock`].
pub(super) struct SurgicalLockCheck<'a> {
    pub(super) session: &'a ActiveCollabSession,
    pub(super) rel_path: &'a str,
    pub(super) old_file_source: &'a str,
    pub(super) op: &'a SurgicalSpanEditOp,
    pub(super) rebased_start: usize,
    pub(super) rebased_end: usize,
    pub(super) clean_desc: &'a str,
    pub(super) caller_role: Option<SessionRole>,
}

/// Checks both live `SessionActor` track locks and in-source `// role_lock:` directives
/// across EVERY track touched by the rebased UTF-8-safe span `rebased_start..rebased_end`
/// AND any `// role_lock:` directives introduced or mutated by `op.replacement_text`,
/// returning `Some(CollabServerEvent::Reject)` when unauthorized.
#[must_use]
pub(super) fn check_surgical_edit_track_lock(
    req: &SurgicalLockCheck<'_>,
) -> Option<CollabServerEvent> {
    if let Err((reason, message)) = check_role_lock_directive_mutation(&RoleLockMutationCheck {
        author: &req.op.peer_id,
        caller_role: req.caller_role,
        session_has_registered_roles: !req.session.peer_roles.is_empty(),
        old_file_source: req.old_file_source,
        session_source: &req.session.source,
        start_byte: req.rebased_start,
        end_byte: req.rebased_end,
        replacement_text: &req.op.replacement_text,
        track_locks: &req.session.track_locks,
    }) {
        return Some(CollabServerEvent::Reject {
            op_id: String::from(req.clean_desc),
            reason,
            message,
        });
    }

    let file_locks = parse_track_role_locks(req.old_file_source);
    let session_locks = parse_track_role_locks(&req.session.source);
    let known_role_lock_tracks: Vec<String> = file_locks
        .iter()
        .chain(session_locks.iter())
        .map(|d| d.track_id.clone())
        .collect();

    let mut touched_lanes = Vec::new();
    if let Some(lane) = infer_lane_from_relative_path(req.rel_path) {
        push_unique_track(&mut touched_lanes, lane);
    }
    for tid in infer_track_ids_for_span(req.old_file_source, req.rebased_start, req.rebased_end) {
        push_unique_track(&mut touched_lanes, tid);
    }
    for tid in infer_tracks_from_span_lines(
        req.session,
        req.old_file_source,
        req.rebased_start,
        req.rebased_end,
        &known_role_lock_tracks,
    ) {
        push_unique_track(&mut touched_lanes, tid);
    }

    let updating_only_role_lock = is_updating_or_clearing_role_lock(
        req.old_file_source,
        req.rebased_start,
        req.rebased_end,
        &req.op.replacement_text,
    );

    check_lanes_against_locks(
        &LaneLockCheckContext {
            session: req.session,
            file_locks: &file_locks,
            session_locks: &session_locks,
            peer_id: &req.op.peer_id,
            caller_role: req.caller_role,
            updating_only_role_lock,
            clean_desc: req.clean_desc,
        },
        &touched_lanes,
    )
}

fn line_byte_ranges(source: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut offset = 0usize;
    for line in source.split('\n') {
        let end = offset + line.len();
        ranges.push((offset, end));
        offset = (end + 1).min(source.len());
    }
    ranges
}

fn collect_diff_touched_tracks_for_file(
    session: &ActiveCollabSession,
    rel_path: &str,
    old_src: &str,
    new_src: &str,
    known_role_lock_tracks: &[String],
) -> Vec<String> {
    let mut touched = Vec::new();
    if let Some(lane) = infer_lane_from_relative_path(rel_path) {
        push_unique_track(&mut touched, lane);
    }
    let old_lines: Vec<&str> = old_src.split('\n').collect();
    let new_lines: Vec<&str> = new_src.split('\n').collect();
    let mut prefix = 0usize;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix + prefix < old_lines.len()
        && suffix + prefix < new_lines.len()
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let old_end = old_lines.len().saturating_sub(suffix);
    let new_end = new_lines.len().saturating_sub(suffix);
    let mut new_mid_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for &line in &new_lines[prefix..new_end] {
        *new_mid_counts.entry(line).or_insert(0) += 1;
    }
    let mut old_mid_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for &line in &old_lines[prefix..old_end] {
        *old_mid_counts.entry(line).or_insert(0) += 1;
    }
    let old_ranges = line_byte_ranges(old_src);
    for (idx, &line) in old_lines.iter().enumerate().take(old_end).skip(prefix) {
        let old_c = old_mid_counts.get(line).map_or(0, |&c| c);
        let new_c = new_mid_counts.get(line).map_or(0, |&c| c);
        if old_c > new_c
            && let Some(&(s, e)) = old_ranges.get(idx)
        {
            for tid in infer_track_ids_for_span(old_src, s, e) {
                push_unique_track(&mut touched, tid);
            }
            for tid in infer_tracks_from_span_lines(session, old_src, s, e, known_role_lock_tracks)
            {
                push_unique_track(&mut touched, tid);
            }
        }
    }
    let new_ranges = line_byte_ranges(new_src);
    for (idx, &line) in new_lines.iter().enumerate().take(new_end).skip(prefix) {
        let old_c = old_mid_counts.get(line).map_or(0, |&c| c);
        let new_c = new_mid_counts.get(line).map_or(0, |&c| c);
        if new_c > old_c
            && let Some(&(s, e)) = new_ranges.get(idx)
        {
            for tid in infer_track_ids_for_span(new_src, s, e) {
                push_unique_track(&mut touched, tid);
            }
            for tid in infer_tracks_from_span_lines(session, new_src, s, e, known_role_lock_tracks)
            {
                push_unique_track(&mut touched, tid);
            }
        }
    }
    touched
}

/// Checks track locks across a full multi-file replacement (`RestoreRevision`, `checkout_dag_revision`,
/// HTTP `LoadScript` / `LoadWorkspaceFiles`), comparing changed lines per file against active locks
/// and in-source `// role_lock:` directives.
#[must_use]
pub(super) fn check_full_file_diff_track_locks(
    session: &ActiveCollabSession,
    peer_id: &str,
    caller_role: Option<SessionRole>,
    prev_files: &BTreeMap<String, String>,
    next_files: &BTreeMap<String, String>,
    clean_desc: &str,
) -> Option<CollabServerEvent> {
    let session_locks = parse_track_role_locks(&session.source);
    let mut all_paths: Vec<String> = Vec::new();
    for k in prev_files.keys().chain(next_files.keys()) {
        if !all_paths.iter().any(|existing| existing == k) {
            all_paths.push(k.clone());
        }
    }
    for rel_path in &all_paths {
        let old_src = prev_files.get(rel_path).map_or("", String::as_str);
        let new_src = next_files.get(rel_path).map_or("", String::as_str);
        if old_src == new_src {
            continue;
        }
        if let Err((reason, message)) = check_role_lock_directive_mutation(&RoleLockMutationCheck {
            author: peer_id,
            caller_role,
            session_has_registered_roles: !session.peer_roles.is_empty(),
            old_file_source: old_src,
            session_source: &session.source,
            start_byte: 0,
            end_byte: old_src.len(),
            replacement_text: new_src,
            track_locks: &session.track_locks,
        }) {
            return Some(CollabServerEvent::Reject {
                op_id: String::from(clean_desc),
                reason,
                message,
            });
        }
        let file_locks = parse_track_role_locks(old_src);
        let known_tracks: Vec<String> = file_locks
            .iter()
            .chain(session_locks.iter())
            .map(|d| d.track_id.clone())
            .collect();
        let touched = collect_diff_touched_tracks_for_file(
            session,
            rel_path,
            old_src,
            new_src,
            &known_tracks,
        );
        let only_rl = is_updating_or_clearing_role_lock(old_src, 0, old_src.len(), new_src);
        if let Some(rej) = check_lanes_against_locks(
            &LaneLockCheckContext {
                session,
                file_locks: &file_locks,
                session_locks: &session_locks,
                peer_id,
                caller_role,
                updating_only_role_lock: only_rl,
                clean_desc,
            },
            &touched,
        ) {
            return Some(rej);
        }
    }
    None
}

/// Parameter bundle for [`super::CollabSessionManager::check_bridge_file_edit_track_locks`].
#[derive(Debug)]
pub struct BridgeFileEditLockCheck<'a> {
    pub session_hash: &'a str,
    pub peer_id: Option<&'a str>,
    pub caller_role: Option<SessionRole>,
    pub rel_path: &'a str,
    pub start_byte: usize,
    pub end_byte: usize,
    pub replacement_text: &'a str,
}

impl super::CollabSessionManager {
    /// Validates track locks and `// role_lock:` directives for a single-file span replacement
    /// submitted via HTTP bridge commands (`ApplySurgicalEdit`, `ApplyWorkspaceSurgicalEdit`, etc.).
    ///
    /// Strictly read-only when `session_hash` does not yet exist.
    /// # Errors
    /// Returns a human-readable rejection reason when a locked track or directive is violated.
    pub fn check_bridge_file_edit_track_locks(
        &self,
        req: &BridgeFileEditLockCheck<'_>,
    ) -> Result<(), String> {
        let norm_hash = super::normalize_session_hash(req.session_hash);
        match self.session_exists(&norm_hash) {
            Ok(true) => {}
            Ok(false) => return Ok(()),
            Err(err) => {
                tracing::warn!(session_hash = %norm_hash, error = %err, "Failed checking session existence for lock validation");
                return Ok(());
            }
        }
        let actor_state = self.get_actor(&norm_hash).map(|a| {
            let g = super::lock_unpoisoned(&a);
            (g.track_locks().clone(), g.peer_roles().clone())
        });
        let target_path = if req.rel_path.trim().is_empty() {
            "main.tona"
        } else {
            req.rel_path.trim()
        };
        let peer = req.peer_id.unwrap_or("");
        self.with_session_mut(&norm_hash, |session| {
            if let Some((ref actor_locks, ref actor_roles)) = actor_state {
                for (k, v) in actor_locks {
                    session.track_locks.insert(k.clone(), v.clone());
                }
                for (k, v) in actor_roles {
                    session.peer_roles.insert(k.clone(), *v);
                }
            }
            let old_file_source = session.files.get(target_path).cloned().unwrap_or_else(|| {
                if target_path == "main.tona" {
                    session.source.clone()
                } else {
                    String::new()
                }
            });
            let safe_start = clamp_floor_char_boundary(&old_file_source, req.start_byte);
            let safe_end = clamp_ceil_char_boundary(&old_file_source, req.end_byte).max(safe_start);
            let op = SurgicalSpanEditOp::for_file(
                peer,
                session.revision,
                target_path,
                safe_start,
                safe_end,
                req.replacement_text,
                "http_bridge_edit",
            );
            if let Some(CollabServerEvent::Reject { message, .. }) =
                check_surgical_edit_track_lock(&SurgicalLockCheck {
                    session,
                    rel_path: target_path,
                    old_file_source: &old_file_source,
                    op: &op,
                    rebased_start: safe_start,
                    rebased_end: safe_end,
                    clean_desc: "http_bridge_edit",
                    caller_role: req.caller_role,
                })
            {
                return Err(message);
            }
            Ok(())
        })
    }

    /// Validates track locks and `// role_lock:` directives across a multi-file replacement
    /// submitted via HTTP bridge commands (`LoadScript`, `LoadWorkspaceFiles`, etc.).
    ///
    /// Strictly read-only when `session_hash` does not yet exist.
    /// # Errors
    /// Returns a human-readable rejection reason when a locked track or directive is violated.
    pub fn check_bridge_files_replacement_track_locks(
        &self,
        session_hash: &str,
        peer_id: Option<&str>,
        caller_role: Option<SessionRole>,
        next_files: &BTreeMap<String, String>,
    ) -> Result<(), String> {
        let norm_hash = super::normalize_session_hash(session_hash);
        match self.session_exists(&norm_hash) {
            Ok(true) => {}
            Ok(false) => return Ok(()),
            Err(err) => {
                tracing::warn!(session_hash = %norm_hash, error = %err, "Failed checking session existence for multi-file lock validation");
                return Ok(());
            }
        }
        let actor_state = self.get_actor(&norm_hash).map(|a| {
            let g = super::lock_unpoisoned(&a);
            (g.track_locks().clone(), g.peer_roles().clone())
        });
        let peer = peer_id.unwrap_or("");
        self.with_session_mut(&norm_hash, |session| {
            if let Some((ref actor_locks, ref actor_roles)) = actor_state {
                for (k, v) in actor_locks {
                    session.track_locks.insert(k.clone(), v.clone());
                }
                for (k, v) in actor_roles {
                    session.peer_roles.insert(k.clone(), *v);
                }
            }
            let prev_files = session.files.clone();
            if let Some(CollabServerEvent::Reject { message, .. }) =
                check_full_file_diff_track_locks(
                    session,
                    peer,
                    caller_role,
                    &prev_files,
                    next_files,
                    "http_bridge_replace",
                )
            {
                return Err(message);
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use alloc::collections::BTreeMap;

    use crate::collab::{
        CollabIntentOp, CollabServerEvent, CollabSessionManager, MultiFileSurgicalEdit,
        OpLogRecord, ServerEnvelope, SessionRejectReason, SessionStorageBackend,
        SurgicalSpanEditOp, TextSpanPatch,
    };

    #[test]
    fn gate_r_h1_closes_multifile_mix_song_case_role_lock_and_multiline_continuation_bypasses() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mgr = CollabSessionManager::new(
            SessionStorageBackend::new(dir.path(), None).expect("storage"),
        );
        let hash = "h1lockbypass1";
        let main_src = concat!(
            "bpm: 124\n",
            "// role_lock: bass @alice\n",
            "bass = Saw(\n",
            "    voices: 4,\n",
            "    cutoff: 400hz\n",
            ")\n",
            "    .lpf(cutoff: 800hz)\n",
            "lead = PolySynth(cutoff: 1200hz)\n",
            "#intro 2bars {\n",
            "    bass [C2 _ G1 _]\n",
            "    lead [C4 _ E4 _]\n",
            "}\n",
            "mix {\n",
            "    bass -6db\n",
            "    lead -3db\n",
            "}\n",
            "song {\n",
            "    bass 1 #intro\n",
            "}\n",
        );
        let lane_src = "bass = Saw(cutoff: 400hz)\n";
        let _tree = mgr
            .seed_multi_file_workspace(
                hash,
                BTreeMap::from([
                    (String::from("main.tona"), String::from(main_src)),
                    (String::from("tracks/bass.tona"), String::from(lane_src)),
                ]),
            )
            .expect("seed");

        // 1. MultiFileEdit on locked main.tona AND locked tracks/bass.tona MUST reject for @bob!
        let c400_main = main_src.find("400hz").expect("400hz");
        let main_err = mgr
            .apply_multi_file_edit(
                hash,
                MultiFileSurgicalEdit {
                    peer_id: String::from("@bob"),
                    base_revision: 1,
                    relative_file_path: String::from("main.tona"),
                    start_byte: c400_main,
                    end_byte: c400_main + 5,
                    replacement_text: String::from("999hz"),
                    timestamp_us: 100,
                },
            )
            .expect_err("MultiFileEdit on locked main.tona must reject");
        assert!(main_err.contains("locked"), "got {main_err}");
        let c400_lane = lane_src.find("400hz").expect("lane 400hz");
        let lane_err = mgr
            .apply_multi_file_edit(
                hash,
                MultiFileSurgicalEdit {
                    peer_id: String::from("@bob"),
                    base_revision: 1,
                    relative_file_path: String::from("tracks/bass.tona"),
                    start_byte: c400_lane,
                    end_byte: c400_lane + 5,
                    replacement_text: String::from("999hz"),
                    timestamp_us: 101,
                },
            )
            .expect_err("MultiFileEdit on locked tracks/bass.tona must reject");
        assert!(lane_err.contains("locked"), "got {lane_err}");

        // 2. SessionActor::submit_op enforces in-source `// role_lock: bass @alice` on:
        //    (a) indented arg inside multi-line `bass = Saw(\n    cutoff: 400hz\n)`
        //    (b) continuation method `.lpf(cutoff: 800hz)`
        //    (c) `mix { bass -6db }` row
        //    (d) `song { bass 1 #intro }` row
        for needle in ["400hz", "800hz", "-6db", "1 #intro"] {
            let pos = main_src.find(needle).expect(needle);
            let env = mgr
                .submit_session_op(
                    hash,
                    OpLogRecord::new_span_patch(
                        format!("op_bob_{needle}"),
                        "@bob",
                        1,
                        TextSpanPatch::for_file("main.tona", pos, pos + needle.len(), "777"),
                    ),
                )
                .expect("submit");
            assert!(
                matches!(
                    env,
                    ServerEnvelope::Reject {
                        reason: SessionRejectReason::TrackLockedByPeer { ref track_id, .. },
                        ..
                    } if track_id.eq_ignore_ascii_case("bass")
                ),
                "Expected TrackLockedByPeer(bass) for '{needle}', got {env:?}"
            );
        }

        // 3. Case-insensitive track_locks (`"Lead"` locks `"lead"`):
        let lock_env = mgr
            .submit_session_op(
                hash,
                OpLogRecord::new_intent(
                    "op_lock_lead",
                    "@alice",
                    1,
                    CollabIntentOp::SetTrackLock {
                        track_id: String::from("Lead"),
                        owner: Some(String::from("@alice")),
                    },
                ),
            )
            .expect("lock Lead");
        assert!(matches!(lock_env, ServerEnvelope::GovernanceUpdated { .. }));
        let lead_c = main_src.find("1200hz").expect("1200hz");
        let ci_reject = mgr
            .submit_session_op(
                hash,
                OpLogRecord::new_span_patch(
                    "op_bob_lead_ci",
                    "@bob",
                    1,
                    TextSpanPatch::for_file("main.tona", lead_c, lead_c + 6, "2000hz"),
                ),
            )
            .expect("submit lead");
        assert!(matches!(
            ci_reject,
            ServerEnvelope::Reject {
                reason: SessionRejectReason::TrackLockedByPeer { .. },
                ..
            }
        ));

        // Unlock Lead -> @bob CAN edit unlocked sibling `lead [C4 _ E4 _]` inside `#intro`!
        let _unlock = mgr
            .submit_session_op(
                hash,
                OpLogRecord::new_intent(
                    "op_unlock_lead",
                    "@alice",
                    1,
                    CollabIntentOp::SetTrackLock {
                        track_id: String::from("lead"),
                        owner: None,
                    },
                ),
            )
            .expect("unlock lead");
        let lead_pat = main_src.find("C4 _ E4 _").expect("lead pat");
        let sibling_ok = mgr
            .apply_surgical_edit(
                hash,
                SurgicalSpanEditOp::for_file(
                    "@bob",
                    1,
                    "main.tona",
                    lead_pat,
                    lead_pat + 9,
                    "D4 _ F4 _",
                    "bob edits unlocked sibling lead",
                ),
            )
            .expect("sibling lead edit");
        assert!(matches!(sibling_ok, CollabServerEvent::EditApplied { .. }));
    }
}
