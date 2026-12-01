//! Single-pass batched multi-clip AST mutations on `song { ... }` (`M40.8`).
//!
//! Parses `song { }` once, applies an arbitrary slice of [`BatchedClipMutationSpec`] operations
//! directly against the in-memory `Vec<SongRow>` with shared [`LensMeterMap`] and overlap
//! trimming, serializes `song { }` once, and formats the resulting script once — eliminating all
//! per-clip `extract_document_lens`, `parse_script`, and `format_script` loops.

use alloc::{format, string::String, vec::Vec};

use super::{
    song_mutations::{
        LensMeterMap, SongClipMutation,
        audio_clip_ops::extract_clip_properties_patch,
        clip_resolution::SongTrackRef,
        clip_targeting::{detach_track_if_uncovered, ensure_target_track_row_ext},
        cross_track_section::materialize_cross_track_section_clip,
        extract_source_beats_per_bar, format_song_block_content, parse_and_locate_song_block,
        row_mutations::mutate_song_track_row_by_spec,
    },
    song_track_overlap::resolve_batched_overlaps_with_bpb,
};
use crate::{
    ast::{SongBlock, SongClipContent, SongRow},
    lens::TonaDocumentLens,
    types::Statement,
};

/// One clip-level mutation step within a single-pass [`apply_batched_song_clip_mutations_to_source`] batch.
#[derive(Debug, Clone)]
pub struct BatchedClipMutationSpec {
    /// Source track identifier (UI track id or declared `.tona` variable name).
    pub track_id: String,
    /// Target clip identifier (`name: "..."` or derived `<track>_<section>` id).
    pub clip_id: String,
    /// Mutation to apply to the resolved clip row.
    pub mutation: SongClipMutation,
}

impl BatchedClipMutationSpec {
    /// Constructs a new [`BatchedClipMutationSpec`].
    #[must_use]
    pub fn new(
        track_id: impl Into<String>,
        clip_id: impl Into<String>,
        mutation: SongClipMutation,
    ) -> Self {
        Self {
            track_id: track_id.into(),
            clip_id: clip_id.into(),
            mutation,
        }
    }
}

/// Outcome returned by [`apply_batched_song_clip_mutations_to_source`].
#[derive(Debug, Clone)]
pub struct BatchedClipMutationOutcome {
    /// Updated canonical `.tona` script formatted in a single pass.
    pub new_source: String,
    /// Number of specs in the batch that successfully mutated `song { }`.
    pub applied_count: usize,
    /// Number of specs skipped because their clip ID no longer existed (e.g. duplicate IDs).
    pub skipped_count: usize,
}

const PREFIX_CACHE_CAPACITY: usize = 8;
const CHUNK_CACHE_CAPACITY: usize = 64;

static CHUNK_FMT_CACHE: spin::Mutex<alloc::collections::VecDeque<(String, String)>> =
    spin::Mutex::new(alloc::collections::VecDeque::new());
static PREFIX_FMT_CACHE: spin::Mutex<alloc::collections::VecDeque<(String, String)>> =
    spin::Mutex::new(alloc::collections::VecDeque::new());

/// Records the canonical pre-`song {}` prefix of an already-formatted `.tona` document so subsequent
/// tail-only `song {}` edits (`PasteClips`, `DeleteClips`) skip re-formatting untouched prefixes.
pub(crate) fn seed_canonical_prefix_from_formatted_script(formatted_source: &str) {
    let Some(tail_start) =
        crate::lens::incremental::find_clean_tail_block_byte_start(formatted_source)
    else {
        return;
    };
    if tail_start == 0
        || !formatted_source[tail_start..]
            .trim_start()
            .starts_with("song")
    {
        return;
    }
    let raw_prefix = &formatted_source[..tail_start];
    let trimmed_prefix = String::from(raw_prefix.trim_end_matches('\n'));
    let mut q = PREFIX_FMT_CACHE.lock();
    q.retain(|(k, _)| k != raw_prefix);
    if q.len() >= PREFIX_CACHE_CAPACITY {
        q.pop_front();
    }
    q.push_back((String::from(raw_prefix), trimmed_prefix));
}

/// Pre-warms per-block formatting cache from an already-canonical `tona_fmt` output (`M40.8`).
pub(crate) fn warm_formatted_script_blocks(formatted_script: &str) {
    if let Some((ss, _)) =
        crate::lens::incremental_song::find_trailing_song_block_span(formatted_script)
        && ss > 0
    {
        let raw_prefix = &formatted_script[..ss];
        let trimmed_prefix = String::from(raw_prefix.trim_end_matches('\n'));
        let mut pq = PREFIX_FMT_CACHE.lock();
        if !pq.iter().any(|(k, _)| k == raw_prefix) {
            if pq.len() >= PREFIX_CACHE_CAPACITY {
                pq.pop_front();
            }
            pq.push_back((String::from(raw_prefix), trimmed_prefix));
        }
    }
    let Some(blocks) = split_canonical_top_level_blocks(formatted_script) else {
        return;
    };
    let mut q = CHUNK_FMT_CACHE.lock();
    for blk in blocks {
        if blk.starts_with("song") || q.iter().any(|(k, _)| k == blk) {
            continue;
        }
        if q.len() >= CHUNK_CACHE_CAPACITY {
            q.pop_front();
        }
        let owned = String::from(blk);
        q.push_back((owned.clone(), owned));
    }
}

struct BpmAndMixSpans {
    bpm: Option<(usize, usize)>,
    mix: Option<(usize, usize)>,
}

struct PrefixFmtEdit {
    old_span: (usize, usize),
    new_span: (usize, usize),
    replacement: String,
}

#[must_use]
fn split_bpm_and_mix_for_fmt(prefix: &str) -> BpmAndMixSpans {
    let mut bpm = None;
    let mut offset = 0usize;
    for line in prefix.split_inclusive('\n') {
        let trimmed = line.trim_start_matches([' ', '\t']);
        if trimmed.starts_with("bpm:") {
            if bpm.is_some() {
                return BpmAndMixSpans {
                    bpm: None,
                    mix: None,
                };
            }
            let line_end = offset + line.trim_end_matches(['\r', '\n']).len();
            bpm = Some((offset, line_end));
        }
        offset += line.len();
    }
    let mix = crate::lens::incremental::find_single_mix_block_byte_span(prefix);
    BpmAndMixSpans { bpm, mix }
}

#[must_use]
fn try_splice_incremental_prefix_format(
    prev_raw: &str,
    prev_fmt: &str,
    raw_prefix: &str,
) -> Option<String> {
    if prev_raw.trim_end_matches('\n') != prev_fmt.trim_end_matches('\n') {
        return None;
    }
    let old_spans = split_bpm_and_mix_for_fmt(prev_raw);
    let new_spans = split_bpm_and_mix_for_fmt(raw_prefix);
    let mut edits: Vec<PrefixFmtEdit> = Vec::new();
    match (old_spans.bpm, new_spans.bpm) {
        (Some(ob), Some(nb)) if prev_raw[ob.0..ob.1] != raw_prefix[nb.0..nb.1] => {
            let f = crate::formatter::tona_fmt(&raw_prefix[nb.0..nb.1]);
            edits.push(PrefixFmtEdit {
                old_span: ob,
                new_span: nb,
                replacement: String::from(f.trim_end_matches('\n')),
            });
        }
        (None, None) | (Some(_), Some(_)) => {}
        _ => return None,
    }
    match (old_spans.mix, new_spans.mix) {
        (Some(om), Some(nm)) if prev_raw[om.0..om.1] != raw_prefix[nm.0..nm.1] => {
            let f = crate::formatter::tona_fmt(&raw_prefix[nm.0..nm.1]);
            edits.push(PrefixFmtEdit {
                old_span: om,
                new_span: nm,
                replacement: String::from(f.trim_matches('\n')),
            });
        }
        (None, None) | (Some(_), Some(_)) => {}
        _ => return None,
    }
    if edits.is_empty() {
        return None;
    }
    edits.sort_by_key(|e| e.old_span.0);
    for w in edits.windows(2) {
        if w[0].old_span.1 > w[1].old_span.0 || w[0].new_span.1 > w[1].new_span.0 {
            return None;
        }
    }
    let mut old_cur = 0usize;
    let mut new_cur = 0usize;
    let mut out = String::with_capacity(raw_prefix.len() + 8);
    for edit in &edits {
        let (os, oe) = edit.old_span;
        let (ns, ne) = edit.new_span;
        if prev_raw.get(old_cur..os) != raw_prefix.get(new_cur..ns) {
            return None;
        }
        out.push_str(&raw_prefix[new_cur..ns]);
        out.push_str(&edit.replacement);
        old_cur = oe;
        new_cur = ne;
    }
    if prev_raw.get(old_cur..) != raw_prefix.get(new_cur..) {
        return None;
    }
    out.push_str(&raw_prefix[new_cur..]);
    Some(String::from(out.trim_end_matches('\n')))
}

fn format_block_chunk_cached(chunk: &str) -> String {
    {
        let mut q = CHUNK_FMT_CACHE.lock();
        if let Some(pos) = q.iter().position(|(k, _)| k == chunk)
            && let Some(entry) = q.remove(pos)
        {
            let out = entry.1.clone();
            q.push_back(entry);
            return out;
        }
    }
    let formatted = crate::formatter::format_script(chunk);
    let trimmed = String::from(formatted.trim_matches('\n'));
    let mut q = CHUNK_FMT_CACHE.lock();
    if q.len() >= CHUNK_CACHE_CAPACITY {
        q.pop_front();
    }
    q.push_back((String::from(chunk), trimmed.clone()));
    trimmed
}

fn split_canonical_top_level_blocks(raw_prefix: &str) -> Option<Vec<&str>> {
    let bytes = raw_prefix.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut blocks = Vec::new();
    let mut block_start = 0usize;
    let mut i = 0usize;
    let mut saw_section = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => depth -= 1,
            b'\n' if depth == 0 && bytes.get(i + 1) == Some(&b'\n') => {
                let slice = raw_prefix[block_start..i].trim();
                if !slice.is_empty() {
                    if slice.starts_with('#') {
                        saw_section = true;
                    } else if saw_section && slice.starts_with("mix") {
                        return None;
                    }
                    blocks.push(slice);
                }
                while i < bytes.len() && bytes[i] == b'\n' {
                    i += 1;
                }
                block_start = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    let tail = raw_prefix[block_start..].trim();
    if !tail.is_empty() {
        if tail.starts_with('#') {
            saw_section = true;
        } else if saw_section && tail.starts_with("mix") {
            return None;
        }
        blocks.push(tail);
    }
    if depth != 0 || blocks.len() < 2 || !saw_section {
        return None;
    }
    Some(blocks)
}

pub(in crate::lens::workspace) fn format_prefix_cached(raw_prefix: &str) -> String {
    let cached_snapshot: Vec<(String, String)> = {
        let mut q = PREFIX_FMT_CACHE.lock();
        if let Some(pos) = q.iter().position(|(k, _)| k == raw_prefix)
            && let Some(entry) = q.remove(pos)
        {
            let out = entry.1.clone();
            q.push_back(entry);
            return out;
        }
        q.iter().rev().cloned().collect()
    };
    if let Some(spliced) = cached_snapshot.iter().find_map(|(prev_raw, prev_fmt)| {
        try_splice_incremental_prefix_format(prev_raw, prev_fmt, raw_prefix)
    }) {
        let mut q = PREFIX_FMT_CACHE.lock();
        q.retain(|(k, _)| k != raw_prefix);
        if q.len() >= PREFIX_CACHE_CAPACITY {
            q.pop_front();
        }
        q.push_back((String::from(raw_prefix), spliced.clone()));
        return spliced;
    }
    let formatted = if let Some(blocks) = split_canonical_top_level_blocks(raw_prefix) {
        let rendered: Vec<String> = blocks.into_iter().map(format_block_chunk_cached).collect();
        rendered.join("\n\n")
    } else {
        crate::formatter::format_script(raw_prefix)
    };
    let mut q = PREFIX_FMT_CACHE.lock();
    q.retain(|(k, _)| k != raw_prefix);
    if q.len() >= PREFIX_CACHE_CAPACITY {
        q.pop_front();
    }
    q.push_back((String::from(raw_prefix), formatted.clone()));
    formatted
}

pub(in crate::lens::workspace) fn locate_song_block_cached(
    source: &str,
    lens: &TonaDocumentLens,
) -> Result<(String, usize, usize, SongBlock), String> {
    if let Some(cached) = crate::lens::peek_cached_compile(source)
        && let Some(ref ast) = cached.ast
        && let Some(sb) = ast.body.iter().find_map(|s| match s {
            Statement::Song(b) => Some(b),
            _ => None,
        })
        && let Some((ss, se)) = sb.span
        && ss < se
        && se <= source.len()
    {
        return Ok((String::from(source), ss, se, sb.clone()));
    }
    parse_and_locate_song_block(source, lens)
}

struct ResolvedBatchItem {
    seq_1based: usize,
    ident: String,
    effective_clip_id: String,
    keep_auto_name: bool,
    effective_mutation: SongClipMutation,
    rewritten_sec_ref: Option<String>,
}

fn prepare_batch_item_on_pre_batch_rows(
    working_source: &mut String,
    song_span: &mut (usize, usize),
    rows: &mut Vec<SongRow>,
    spec: &BatchedClipMutationSpec,
    seq_1based: usize,
    active_lens: &TonaDocumentLens,
    meter_map: &LensMeterMap,
) -> Result<ResolvedBatchItem, String> {
    let ident = crate::ffi_clip_derivation::resolve_script_track_ident(&spec.track_id, active_lens);
    let track = SongTrackRef {
        track_id: &spec.track_id,
        ident: &ident,
    };

    let prop_patch = extract_clip_properties_patch(&spec.mutation);
    let fallback_start = prop_patch.as_ref().and_then(|p| p.start_beat);
    let allow_fuzzy = prop_patch.is_some()
        || matches!(
            spec.mutation,
            SongClipMutation::Gain { .. } | SongClipMutation::Fade { .. }
        );

    let (mut target_idx, effective_clip_id, keep_auto_name) = ensure_target_track_row_ext(
        rows,
        track,
        &spec.clip_id,
        fallback_start,
        allow_fuzzy,
        active_lens,
        meter_map,
    )?;

    let cross_dest_raw = match &spec.mutation {
        SongClipMutation::Move {
            target_track_id: Some(d),
            ..
        }
        | SongClipMutation::Paste {
            target_track_id: Some(d),
            ..
        } if !d.trim().is_empty() && !track.matches(d.trim()) => Some(d.trim()),
        _ => None,
    };

    let mut effective_mutation = spec.mutation.clone();
    let mut rewritten_sec_ref: Option<String> = None;

    if let Some(dest_raw) = cross_dest_raw {
        let dest_ident =
            crate::ffi_clip_derivation::resolve_script_track_ident(dest_raw, active_lens);
        if !track.matches(&dest_ident) {
            let dest_ref = SongTrackRef {
                track_id: dest_raw,
                ident: &dest_ident,
            };
            detach_track_if_uncovered(rows, dest_ref, active_lens, meter_map);
            target_idx = rows
                .iter()
                .position(|r| {
                    matches!(
                        r,
                        SongRow::Track(t)
                            if track.matches(&t.track)
                                && t.name() == Some(effective_clip_id.as_str())
                    )
                })
                .unwrap_or(target_idx);

            if let Some(SongRow::Track(src_row)) = rows.get(target_idx)
                && let SongClipContent::SectionRef(ref sec_name) = src_row.content
                && let Some((new_sec, (ns_start, ns_end))) = materialize_cross_track_section_clip(
                    working_source,
                    sec_name,
                    &ident,
                    &dest_ident,
                    active_lens,
                )
            {
                *song_span = (ns_start, ns_end);
                rewritten_sec_ref = Some(format!("#{new_sec}"));
            }

            match &mut effective_mutation {
                SongClipMutation::Move {
                    target_track_id, ..
                }
                | SongClipMutation::Paste {
                    target_track_id, ..
                } => {
                    *target_track_id = Some(dest_ident);
                }
                _ => {}
            }
        }
    }

    Ok(ResolvedBatchItem {
        seq_1based,
        ident,
        effective_clip_id,
        keep_auto_name,
        effective_mutation,
        rewritten_sec_ref,
    })
}

fn execute_prepared_batch_item(
    rows: &mut Vec<SongRow>,
    item: &ResolvedBatchItem,
    active_lens: &TonaDocumentLens,
    meter_map: &LensMeterMap,
) -> Result<(), String> {
    let target_idx = rows
        .iter()
        .position(|r| {
            matches!(
                r,
                SongRow::Track(t)
                    if t.track.eq_ignore_ascii_case(&item.ident)
                        && t.name() == Some(item.effective_clip_id.as_str())
            )
        })
        .ok_or_else(|| {
            format!(
                "Clip '{}' on track '{}' no longer present in song block",
                item.effective_clip_id, item.ident
            )
        })?;

    mutate_song_track_row_by_spec(
        rows,
        target_idx,
        &item.effective_clip_id,
        &item.effective_mutation,
        active_lens,
        meter_map,
        item.keep_auto_name,
    )?;

    let winner_idx = match item.effective_mutation {
        SongClipMutation::Move { .. } | SongClipMutation::Trim { .. } => Some(target_idx),
        SongClipMutation::Duplicate | SongClipMutation::Paste { .. } => Some(target_idx + 1),
        _ => None,
    };

    if let Some(ref new_sec_tag) = item.rewritten_sec_ref {
        let mutated_row_idx = winner_idx.unwrap_or(target_idx);
        if let Some(SongRow::Track(trk)) = rows.get_mut(mutated_row_idx) {
            trk.content = SongClipContent::SectionRef(new_sec_tag.clone());
        }
    }

    if let Some(w_idx) = winner_idx
        && let Some(SongRow::Track(winner_trk)) = rows.get_mut(w_idx)
    {
        winner_trk.loc.offset = item.seq_1based;
    }

    Ok(())
}

/// Applies all `specs` to `source`'s `song { ... }` block in a **single** parse, in-memory AST
/// rewrite, block splice, and canonical `format_script` pass (`M40.8`).
///
/// Executes in three deterministic phases so same-track sibling moves/trims never clobber or
/// shadow each other mid-batch:
/// 1. Resolve & materialize explicit `SongRow::Track` rows against pre-batch positions;
/// 2. Apply all in-memory `SongRow` mutations and tag placement winners (`1..=specs.len()`);
/// 3. Resolve post-batch overlaps once in winner order against final clip spans.
///
/// # Errors
/// Returns an error if `source` cannot be parsed or if a spec fails while `allow_partial == false`.
pub fn apply_batched_song_clip_mutations_to_source(
    source: &str,
    specs: &[BatchedClipMutationSpec],
    lens: &TonaDocumentLens,
    allow_partial: bool,
) -> Result<BatchedClipMutationOutcome, String> {
    if specs.is_empty() {
        return Ok(BatchedClipMutationOutcome {
            new_source: String::from(source),
            applied_count: 0,
            skipped_count: 0,
        });
    }

    let (mut working_source, song_start, song_end, mut song_block) =
        locate_song_block_cached(source, lens)?;
    let mut song_span = (song_start, song_end);
    let refreshed_lens = if lens.sections.is_empty() && working_source != source {
        Some(crate::lens::extract_document_lens(&working_source))
    } else {
        None
    };
    let active_lens = refreshed_lens.as_ref().unwrap_or(lens);
    let default_bpb = extract_source_beats_per_bar(&working_source);
    let meter_map = LensMeterMap::from_rows(&song_block.rows, default_bpb);

    let mut prepared = Vec::with_capacity(specs.len());
    let mut skipped_count = 0usize;
    for (idx, spec) in specs.iter().enumerate() {
        match prepare_batch_item_on_pre_batch_rows(
            &mut working_source,
            &mut song_span,
            &mut song_block.rows,
            spec,
            idx + 1,
            active_lens,
            &meter_map,
        ) {
            Ok(item) => prepared.push(item),
            Err(err) if allow_partial => {
                tracing::debug!(
                    track_id = %spec.track_id,
                    clip_id = %spec.clip_id,
                    error = %err,
                    "Skipped unresolvable clip in batched song mutation"
                );
                skipped_count += 1;
            }
            Err(err) => return Err(err),
        }
    }

    for row in &mut song_block.rows {
        if let SongRow::Track(trk) = row {
            trk.loc.offset = 0;
        }
    }

    let mut applied_count = 0usize;
    let mut any_cross_sec = false;
    for item in &prepared {
        if item.rewritten_sec_ref.is_some() {
            any_cross_sec = true;
        }
        match execute_prepared_batch_item(&mut song_block.rows, item, active_lens, &meter_map) {
            Ok(()) => applied_count += 1,
            Err(err) if allow_partial => {
                tracing::debug!(
                    track_id = %item.ident,
                    clip_id = %item.effective_clip_id,
                    error = %err,
                    "Skipped prepared clip during batched song execution"
                );
                skipped_count += 1;
            }
            Err(err) => return Err(err),
        }
    }

    if applied_count == 0 {
        return Ok(BatchedClipMutationOutcome {
            new_source: String::from(source),
            applied_count: 0,
            skipped_count,
        });
    }

    let overlap_lens_owned =
        any_cross_sec.then(|| crate::lens::extract_document_lens(&working_source));
    let overlap_lens = overlap_lens_owned.as_ref().unwrap_or(active_lens);
    resolve_batched_overlaps_with_bpb(&mut song_block.rows, specs.len(), overlap_lens, default_bpb);

    let prefix_unchanged = song_span.0 > 0
        && song_span.0 <= source.len()
        && working_source.as_bytes().get(..song_span.0) == source.as_bytes().get(..song_span.0);
    let tail_only_song =
        song_span.1 <= working_source.len() && working_source[song_span.1..].trim().is_empty();
    let new_song_text = format_song_block_content(&song_block.rows);
    if prefix_unchanged && tail_only_song {
        let raw_prefix = &working_source[..song_span.0];
        let formatted_prefix = format_prefix_cached(raw_prefix);
        let formatted_song = crate::formatter::format_script(&new_song_text);
        let mut out = String::with_capacity(formatted_prefix.len() + formatted_song.len() + 3);
        out.push_str(formatted_prefix.trim_end_matches('\n'));
        out.push_str("\n\n");
        out.push_str(formatted_song.trim_matches('\n'));
        out.push('\n');
        return Ok(BatchedClipMutationOutcome {
            new_source: out,
            applied_count,
            skipped_count,
        });
    }

    working_source.replace_range(song_span.0..song_span.1, &new_song_text);
    Ok(BatchedClipMutationOutcome {
        new_source: crate::formatter::format_script(&working_source),
        applied_count,
        skipped_count,
    })
}
