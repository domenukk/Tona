//! Bounded LRU caches for canonical lane formatting and [`LaneWorkspace`] explosion (`std` & `no_std`).
//!
//! Eliminates `O(tracks)` redundant `format_script` fixed-point checks and duplicate whole-song
//! recompiles when single-parameter or single-track DAW intents sync `workspace_files` (`M40.8`).

use alloc::{
    collections::{BTreeMap, VecDeque},
    string::{String, ToString},
    vec::Vec,
};
#[cfg(feature = "std")]
use core::cell::RefCell;

use super::{LaneAccumulator, LaneWorkspace};
use crate::{
    formatter::format_script,
    workspace::ownership::{ItemKind, LaneWorkspaceError},
};

const FORMAT_LANE_CACHE_CAPACITY: usize = 96;
const EXPLODE_WORKSPACE_CACHE_CAPACITY: usize = 8;

struct CachedExplodedWorkspace {
    main_source: String,
    workspace: LaneWorkspace,
    rejoined_compile_verified: bool,
}

#[cfg(feature = "std")]
std::thread_local! {
    static FORMAT_CANONICAL_CACHE: RefCell<VecDeque<(String, String)>> =
        const { RefCell::new(VecDeque::new()) };
    static EXPLODE_WORKSPACE_CACHE: RefCell<VecDeque<CachedExplodedWorkspace>> =
        const { RefCell::new(VecDeque::new()) };
}

#[cfg(not(feature = "std"))]
static FORMAT_CANONICAL_CACHE_NO_STD: spin::Mutex<VecDeque<(String, String)>> =
    spin::Mutex::new(VecDeque::new());

#[cfg(not(feature = "std"))]
static EXPLODE_WORKSPACE_CACHE_NO_STD: spin::Mutex<VecDeque<CachedExplodedWorkspace>> =
    spin::Mutex::new(VecDeque::new());

fn with_format_cache<R>(f: impl FnOnce(&mut VecDeque<(String, String)>) -> R) -> R {
    #[cfg(feature = "std")]
    {
        FORMAT_CANONICAL_CACHE.with(|cell| f(&mut cell.borrow_mut()))
    }
    #[cfg(not(feature = "std"))]
    {
        f(&mut FORMAT_CANONICAL_CACHE_NO_STD.lock())
    }
}

fn with_explode_cache<R>(f: impl FnOnce(&mut VecDeque<CachedExplodedWorkspace>) -> R) -> R {
    #[cfg(feature = "std")]
    {
        EXPLODE_WORKSPACE_CACHE.with(|cell| f(&mut cell.borrow_mut()))
    }
    #[cfg(not(feature = "std"))]
    {
        f(&mut EXPLODE_WORKSPACE_CACHE_NO_STD.lock())
    }
}

fn lookup_canonical_format_cache(raw: &str) -> Option<String> {
    with_format_cache(|cache| {
        let pos = cache.iter().position(|(key, _)| key == raw)?;
        let entry = cache.remove(pos)?;
        let out = entry.1.clone();
        cache.push_front(entry);
        Some(out)
    })
}

fn insert_canonical_format_cache(raw: &str, canonical: &str) {
    with_format_cache(|cache| {
        cache.retain(|(key, _)| key != raw);
        if cache.len() >= FORMAT_LANE_CACHE_CAPACITY {
            cache.pop_back();
        }
        cache.push_front((String::from(raw), String::from(canonical)));
    });
}

/// Formats `raw` via [`format_script`], optionally verifying idempotence (`format_script(x) == x`),
/// and memoizes canonical outputs so untouched track lanes finalize in `O(1)` time.
pub(super) fn format_canonical_cached_opts(
    raw: &str,
    path: &str,
    verify_idempotent: bool,
) -> Result<String, LaneWorkspaceError> {
    if let Some(hit) = lookup_canonical_format_cache(raw) {
        return Ok(hit);
    }

    let formatted = format_script(raw);
    if verify_idempotent && formatted != raw && format_script(&formatted) != formatted {
        return Err(LaneWorkspaceError::NotCanonical {
            path: path.to_string(),
        });
    }

    insert_canonical_format_cache(raw, &formatted);
    if formatted != raw {
        insert_canonical_format_cache(&formatted, &formatted);
    }

    Ok(formatted)
}

/// Attempts an $O(1)$ incremental [`LaneWorkspace`] update when `main_source` differs from a
/// cached exploded workspace only on a single top-level `bpm:` setting line (`M40.8`).
#[must_use]
pub(super) fn try_incremental_bpm_exploded_workspace(main_source: &str) -> Option<LaneWorkspace> {
    with_explode_cache(|cache| {
        cache.iter().find_map(|prev| {
            let prev_src = prev.main_source.as_str();
            let common_prefix = prev_src
                .bytes()
                .zip(main_source.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            let p_rem = &prev_src.as_bytes()[common_prefix..];
            let n_rem = &main_source.as_bytes()[common_prefix..];
            let common_suffix = p_rem
                .iter()
                .rev()
                .zip(n_rem.iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            let old_end = prev_src.len() - common_suffix;
            let new_end = main_source.len() - common_suffix;
            if prev_src[common_prefix..old_end].contains('\n')
                || main_source[common_prefix..new_end].contains('\n')
            {
                return None;
            }
            let ls = main_source[..common_prefix]
                .rfind('\n')
                .map_or(0, |idx| idx + 1);
            let n_le = main_source[new_end..]
                .find('\n')
                .map_or(main_source.len(), |r| new_end + r);
            let o_le = prev_src[old_end..]
                .find('\n')
                .map_or(prev_src.len(), |r| old_end + r);
            let old_line = &prev_src[ls..o_le];
            let new_line = &main_source[ls..n_le];
            if !old_line.trim_start().starts_with("bpm:")
                || !new_line.trim_start().starts_with("bpm:")
            {
                return None;
            }
            let formatted_new_line = format_script(new_line);
            let formatted_new_trimmed = formatted_new_line.trim_end_matches('\n');
            let mut updated_main_lines = alloc::vec::Vec::new();
            let mut replaced = 0usize;
            for line in prev.workspace.main_source.lines() {
                if line == old_line || line.trim_start().starts_with("bpm:") {
                    updated_main_lines.push(formatted_new_trimmed);
                    replaced += 1;
                } else {
                    updated_main_lines.push(line);
                }
            }
            if replaced != 1 {
                return None;
            }
            let mut next_main = updated_main_lines.join("\n");
            if prev.workspace.main_source.ends_with('\n') && !next_main.ends_with('\n') {
                next_main.push('\n');
            }
            if let (Some(old_tail), Some(new_tail)) = (
                crate::lens::incremental::find_clean_tail_block_byte_start(prev_src),
                crate::lens::incremental::find_clean_tail_block_byte_start(main_source),
            ) && old_tail > 0
                && new_tail > 0
                && let Some(mut pref) = lookup_prefix_lane_state(&prev_src[..old_tail])
            {
                pref.prefix_source = String::from(&main_source[..new_tail]);
                for (kind, _, text) in &mut pref.main_pieces {
                    if matches!(kind, ItemKind::Setting) && text.trim_start().starts_with("bpm:") {
                        *text = String::from(formatted_new_trimmed);
                    }
                }
                store_prefix_lane_state(pref);
            }
            Some(LaneWorkspace {
                main_source: next_main,
                lanes: prev.workspace.lanes.clone(),
            })
        })
    })
}

/// Attempts an incremental [`LaneWorkspace`] update when `main_source` differs from a cached
/// exploded workspace only inside `mix { }`, updating only the affected lane file(s) (`M40.8`).
#[must_use]
pub(super) fn try_incremental_mix_exploded_workspace(main_source: &str) -> Option<LaneWorkspace> {
    let (new_ms, new_me) = crate::lens::incremental::find_single_mix_block_byte_span(main_source)?;
    let (new_rows, _) = crate::lens::mix::get_mix_block_rows(&main_source[new_ms..new_me])?;
    with_explode_cache(|cache| {
        cache.iter().find_map(|prev| {
            let prev_src = prev.main_source.as_str();
            let (old_ms, old_me) =
                crate::lens::incremental::find_single_mix_block_byte_span(prev_src)?;
            if old_ms != new_ms
                || prev_src.as_bytes().get(..old_ms) != main_source.as_bytes().get(..new_ms)
                || prev_src.as_bytes().get(old_me..) != main_source.as_bytes().get(new_me..)
            {
                return None;
            }
            let (old_rows, _) = crate::lens::mix::get_mix_block_rows(&prev_src[old_ms..old_me])?;
            if old_rows.len() != new_rows.len() {
                return None;
            }
            let mut changed_lanes = Vec::new();
            for (o, n) in old_rows.iter().zip(new_rows.iter()) {
                if o.target != n.target {
                    return None;
                }
                if o != n {
                    if n.is_master() || !prev.workspace.lanes.iter().any(|l| l.track == n.target) {
                        return None;
                    }
                    changed_lanes.push(n.clone());
                }
            }
            let mut lanes = prev.workspace.lanes.clone();
            let mut updated_mix_lines: Vec<(String, String)> = Vec::new();
            for row in changed_lanes {
                let target_track = row.target.clone();
                let lane = lanes.iter_mut().find(|l| l.track == target_track)?;
                let single_mix = crate::lens::mix::format_mix_block_rows(&[row]);
                if let Some(inner_line) = single_mix.lines().nth(1) {
                    updated_mix_lines.push((target_track, String::from(inner_line)));
                }
                if let Some((lms, lme)) =
                    crate::lens::incremental::find_single_mix_block_byte_span(&lane.source)
                {
                    let mut updated = String::with_capacity(lane.source.len() + 16);
                    updated.push_str(&lane.source[..lms]);
                    updated.push_str(&single_mix);
                    updated.push_str(&lane.source[lme..]);
                    lane.source = match format_canonical_cached_opts(&updated, &lane.path, false) {
                        Ok(formatted) => formatted,
                        Err(err) => {
                            tracing::debug!(error = %err, "Incremental mix lane format fallback");
                            return None;
                        }
                    };
                } else {
                    return None;
                }
            }
            if let (Some(old_tail), Some(new_tail)) = (
                crate::lens::incremental::find_clean_tail_block_byte_start(prev_src),
                crate::lens::incremental::find_clean_tail_block_byte_start(main_source),
            ) && old_tail > 0
                && new_tail > 0
                && let Some(mut pref) = lookup_prefix_lane_state(&prev_src[..old_tail])
            {
                pref.prefix_source = String::from(&main_source[..new_tail]);
                for (track, line) in updated_mix_lines {
                    if let Some(acc) = pref.accumulators.get_mut(&track) {
                        acc.replace_single_mix_row(line);
                    }
                }
                store_prefix_lane_state(pref);
            }
            Some(LaneWorkspace {
                main_source: prev.workspace.main_source.clone(),
                lanes,
            })
        })
    })
}

type PartitionedSongLaneRows<'a> = (Vec<&'a str>, BTreeMap<String, Vec<&'a str>>);

fn split_song_global_and_lane_rows<'a>(
    song_slice: &'a str,
    lane_names: &[String],
) -> Option<PartitionedSongLaneRows<'a>> {
    let open = song_slice.find('{')?;
    let close = song_slice.rfind('}')?;
    if open >= close {
        return None;
    }
    let body = &song_slice[open + 1..close];
    let mut globals = Vec::new();
    let mut by_lane: BTreeMap<String, Vec<&'a str>> = BTreeMap::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.contains("//") || trimmed.contains('{') || trimmed.contains('}') {
            return None;
        }
        let first = trimmed.split_whitespace().next().unwrap_or("");
        let root = first.split('.').next().unwrap_or(first);
        if first.starts_with('#')
            || first.as_bytes().first().is_some_and(u8::is_ascii_digit)
            || matches!(root, "loop" | "marker" | "entry" | "bpm" | "meter")
        {
            globals.push(trimmed);
        } else if let Some(lane) = lane_names.iter().find(|l| l.as_str() == root) {
            by_lane.entry(lane.clone()).or_default().push(trimmed);
        } else {
            globals.push(trimmed);
        }
    }
    Some((globals, by_lane))
}

/// Attempts an incremental [`LaneWorkspace`] update when `main_source` differs from a cached
/// exploded workspace only on instrument track rows (including per-track parameter automation rows)
/// inside a trailing `song { }` block (`M40.8`).
#[must_use]
pub(super) fn try_incremental_song_exploded_workspace(main_source: &str) -> Option<LaneWorkspace> {
    let (new_ss, new_se) =
        crate::lens::incremental_song::find_trailing_song_block_span(main_source)?;
    with_explode_cache(|cache| {
        cache.iter().find_map(|prev| {
            let prev_src = prev.main_source.as_str();
            let (old_ss, old_se) =
                crate::lens::incremental_song::find_trailing_song_block_span(prev_src)?;
            if new_ss != old_ss
                || prev_src.as_bytes().get(..old_ss) != main_source.as_bytes().get(..new_ss)
            {
                return None;
            }
            let lane_names: Vec<String> = prev
                .workspace
                .lanes
                .iter()
                .map(|l| l.track.clone())
                .collect();
            let (old_globals, old_by_lane) =
                split_song_global_and_lane_rows(&prev_src[old_ss..old_se], &lane_names)?;
            let (new_globals, new_by_lane) =
                split_song_global_and_lane_rows(&main_source[new_ss..new_se], &lane_names)?;
            if old_globals != new_globals {
                return None;
            }

            let mut dirty_lanes = Vec::new();
            for name in &lane_names {
                if old_by_lane.get(name) != new_by_lane.get(name) {
                    dirty_lanes.push(name.clone());
                }
            }
            if dirty_lanes.len() > 4 {
                return None;
            }
            let mut lanes = prev.workspace.lanes.clone();
            for track_name in dirty_lanes {
                let lane = lanes.iter_mut().find(|l| l.track == track_name)?;
                let base_without_song = if let Some((lss, _)) =
                    crate::lens::incremental_song::find_trailing_song_block_span(&lane.source)
                {
                    lane.source[..lss].trim_end()
                } else {
                    lane.source.trim_end()
                };
                let candidate = match new_by_lane.get(&track_name) {
                    Some(rows) if !rows.is_empty() => {
                        let mut block = String::from("song {\n");
                        for r in rows {
                            block.push_str("    ");
                            block.push_str(r);
                            block.push('\n');
                        }
                        block.push('}');
                        if base_without_song.is_empty() {
                            block
                        } else {
                            alloc::format!("{base_without_song}\n\n{block}")
                        }
                    }
                    _ => String::from(base_without_song),
                };
                lane.source = match format_canonical_cached_opts(&candidate, &lane.path, false) {
                    Ok(formatted) => formatted,
                    Err(err) => {
                        tracing::debug!(error = %err, "Incremental song lane format fallback");
                        return None;
                    }
                };
            }
            Some(LaneWorkspace {
                main_source: prev.workspace.main_source.clone(),
                lanes,
            })
        })
    })
}

/// Returns a cached [`LaneWorkspace`] for `main_source` when available.
#[must_use]
pub(super) fn lookup_exploded_workspace_cache(
    main_source: &str,
    require_rejoined_compile: bool,
) -> Option<LaneWorkspace> {
    with_explode_cache(|cache| {
        let pos = cache.iter().position(|entry| {
            entry.main_source == main_source
                && (!require_rejoined_compile || entry.rejoined_compile_verified)
        })?;
        let entry = cache.remove(pos)?;
        let out = entry.workspace.clone();
        cache.push_front(entry);
        Some(out)
    })
}

/// Stores an exploded [`LaneWorkspace`] for `main_source` in the bounded LRU cache.
pub(super) fn store_exploded_workspace_cache(
    main_source: &str,
    workspace: &LaneWorkspace,
    rejoined_compile_verified: bool,
) {
    with_explode_cache(|cache| {
        if let Some(existing_pos) = cache.iter().position(|e| e.main_source == main_source) {
            let prev_verified = cache[existing_pos].rejoined_compile_verified;
            cache.remove(existing_pos);
            cache.push_front(CachedExplodedWorkspace {
                main_source: String::from(main_source),
                workspace: workspace.clone(),
                rejoined_compile_verified: prev_verified || rejoined_compile_verified,
            });
            return;
        }
        if cache.len() >= EXPLODE_WORKSPACE_CACHE_CAPACITY {
            cache.pop_back();
        }
        cache.push_front(CachedExplodedWorkspace {
            main_source: String::from(main_source),
            workspace: workspace.clone(),
            rejoined_compile_verified,
        });
    });
}

#[derive(Clone)]
pub(super) struct CachedPrefixLaneState {
    pub(super) prefix_source: String,
    pub(super) lane_order: Vec<String>,
    pub(super) main_node_names: Vec<String>,
    pub(super) accumulators: BTreeMap<String, LaneAccumulator>,
    pub(super) main_pieces: Vec<(ItemKind, bool, String)>,
}

static PREFIX_LANE_CACHE: spin::Mutex<VecDeque<CachedPrefixLaneState>> =
    spin::Mutex::new(VecDeque::new());

#[must_use]
pub(super) fn lookup_prefix_lane_state(prefix_source: &str) -> Option<CachedPrefixLaneState> {
    let mut q = PREFIX_LANE_CACHE.lock();
    let pos = q.iter().position(|e| e.prefix_source == prefix_source)?;
    let entry = q.remove(pos)?;
    let cloned = entry.clone();
    q.push_front(entry);
    Some(cloned)
}

pub(super) fn store_prefix_lane_state(state: CachedPrefixLaneState) {
    let mut q = PREFIX_LANE_CACHE.lock();
    q.retain(|e| e.prefix_source != state.prefix_source);
    if q.len() >= 4 {
        q.pop_back();
    }
    q.push_front(state);
}

/// Fast zero-allocation ASCII scanner for the common case where a block row starts directly with
/// an identifier (`drum_00 [...]`, `syn_00: -8db`, `syn_00 5 #build`, `loop 1..65`, `marker ...`).
#[must_use]
pub(super) fn fast_leading_row_ident(text: &str) -> Option<&str> {
    let trimmed = text.trim_start_matches([' ', '\t', '\r', '\n']);
    let bytes = trimmed.as_bytes();
    let &first = bytes.first()?;
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return None;
    }
    let mut end = 1usize;
    while end < bytes.len() {
        let b = bytes[end];
        if b.is_ascii_alphanumeric() || b == b'_' {
            end += 1;
        } else {
            break;
        }
    }
    if end < bytes.len() {
        let next = bytes[end];
        let clean_boundary = matches!(
            next,
            b' ' | b'\t' | b'\r' | b'\n' | b':' | b'[' | b'(' | b'=' | b'.' | b',' | b'>' | b'/'
        );
        if !clean_boundary {
            return None;
        }
    }
    let ident = &trimmed[..end];
    if matches!(
        ident,
        "let"
            | "const"
            | "fn"
            | "if"
            | "else"
            | "for"
            | "in"
            | "use"
            | "macro"
            | "true"
            | "false"
            | "live"
            | "song"
            | "mix"
            | "curve"
            | "video"
            | "shader"
            | "at"
            | "dur"
            | "from"
            | "to"
            | "fade_in"
            | "fade_out"
            | "gain"
            | "mute"
    ) {
        return None;
    }
    Some(ident)
}
