//! Incremental `TonaDocumentLens` -> `serde_json::Value` serializer for [`super::WasmStudioWorker`] (`M40.8`).
//!
//! When consecutive `document_updated` responses share the same declaration + `#section` prefix and
//! differ only in their `mix {}` / `song {}` tail, reuses the pre-serialized JSON subtrees of the
//! unchanged prefix fields (`melodic_sequences`, `drum_patterns`, `drum_racks`, `device_chains`,
//! `eq_lenses`, `filter_lenses`, `adsr_lenses`, `instruments`, `scale_pitches`, `chromatic_pitches`,
//! prefix `semantic_tokens`, and prefix `in_code_values`), avoiding tens of thousands of redundant
//! `serde_json::Map` allocations per UI event.

use alloc::{
    collections::{BTreeMap, VecDeque},
    string::String,
    vec::Vec,
};
use core::cell::RefCell;

use tonalang::{
    ast::SongBlock, lens::TonaDocumentLens, runtime::SampleBuffer, types::CompiledGraph,
};

const LENS_JSON_CACHE_SLOTS: usize = 2;

struct CachedArrangementClipsJson {
    prefix_source: String,
    sample_bank_generation: u64,
    global_song_lines: Vec<String>,
    by_track_rows: BTreeMap<String, Vec<String>>,
    by_track_json: serde_json::Map<String, serde_json::Value>,
}

struct CachedPrefixLensJson {
    prefix_source: String,
    tail_byte: usize,
    prefix_semantic_len: usize,
    prefix_values_len: usize,
    prefix_melodic_len: usize,
    prefix_drum_len: usize,
    base_map: serde_json::Map<String, serde_json::Value>,
    prefix_semantic_vals: Vec<serde_json::Value>,
    prefix_in_code_vals: Vec<serde_json::Value>,
}

type WorkspaceMapsTuple = (
    Vec<String>,
    serde_json::Value,
    serde_json::Map<String, serde_json::Value>,
);

struct CachedWorkspaceMapsJson {
    workspace_cache_epoch: u64,
    project_id: String,
    workspace_rev: u64,
    file_count: usize,
    workspace_track_files: Vec<String>,
    workspace_files_map: serde_json::Map<String, serde_json::Value>,
    track_sources_map: serde_json::Map<String, serde_json::Value>,
}

std::thread_local! {
    static LENS_JSON_CACHE: RefCell<VecDeque<CachedPrefixLensJson>> =
        const { RefCell::new(VecDeque::new()) };
    static ARRANGEMENT_CLIPS_JSON_CACHE: RefCell<Option<CachedArrangementClipsJson>> =
        const { RefCell::new(None) };
    static WORKSPACE_MAPS_JSON_CACHE: RefCell<Option<CachedWorkspaceMapsJson>> =
        const { RefCell::new(None) };
}

#[must_use]
pub(super) fn build_workspace_maps_cached(
    workspace_cache_epoch: u64,
    project_id: &str,
    workspace_rev: u64,
    ws_ref: &BTreeMap<String, String>,
    changed_files: &[String],
) -> WorkspaceMapsTuple {
    let hit = WORKSPACE_MAPS_JSON_CACHE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let entry = borrow.as_mut()?;
        if entry.workspace_cache_epoch != workspace_cache_epoch
            || entry.project_id != project_id
            || entry.file_count != ws_ref.len()
            || entry.workspace_files_map.len() != ws_ref.len()
        {
            return None;
        }
        if entry.workspace_rev == workspace_rev {
            let all_match = ws_ref.iter().all(|(path, src)| {
                entry
                    .workspace_files_map
                    .get(path)
                    .and_then(serde_json::Value::as_str)
                    == Some(src.as_str())
            });
            if !all_match {
                return None;
            }
        } else if entry.workspace_rev.checked_add(1) == Some(workspace_rev) {
            if changed_files.is_empty() || changed_files.len() > 6 {
                return None;
            }
            if !changed_files.iter().all(|path| {
                ws_ref.contains_key(path) && entry.workspace_files_map.contains_key(path)
            }) {
                return None;
            }
            for path in changed_files {
                let file_src = ws_ref.get(path)?;
                let val_str = serde_json::Value::String(file_src.clone());
                if let Some(stem_key) = path
                    .strip_prefix("tracks/")
                    .and_then(|s| s.strip_suffix(".tona"))
                {
                    entry
                        .track_sources_map
                        .insert(String::from(stem_key), val_str.clone());
                    entry
                        .track_sources_map
                        .insert(path.clone(), val_str.clone());
                }
                entry.workspace_files_map.insert(path.clone(), val_str);
            }
            if entry.workspace_files_map.len() != ws_ref.len() {
                return None;
            }
            entry.workspace_rev = workspace_rev;
        } else {
            return None;
        }
        Some((
            entry.workspace_track_files.clone(),
            serde_json::Value::Object(entry.workspace_files_map.clone()),
            entry.track_sources_map.clone(),
        ))
    });
    if let Some(res) = hit {
        return res;
    }

    let workspace_track_files: Vec<String> = ws_ref.keys().cloned().collect();
    let mut workspace_files_map = serde_json::Map::with_capacity(ws_ref.len());
    let mut track_sources_map = serde_json::Map::with_capacity(ws_ref.len() * 2);
    for (path, file_src) in ws_ref {
        let val_str = serde_json::Value::String(file_src.clone());
        if let Some(stem_key) = path
            .strip_prefix("tracks/")
            .and_then(|s| s.strip_suffix(".tona"))
        {
            track_sources_map.insert(String::from(stem_key), val_str.clone());
            track_sources_map.insert(path.clone(), val_str.clone());
        }
        workspace_files_map.insert(path.clone(), val_str);
    }
    WORKSPACE_MAPS_JSON_CACHE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let entry = borrow.insert(CachedWorkspaceMapsJson {
            workspace_cache_epoch,
            project_id: String::from(project_id),
            workspace_rev,
            file_count: ws_ref.len(),
            workspace_track_files,
            workspace_files_map,
            track_sources_map,
        });
        (
            entry.workspace_track_files.clone(),
            serde_json::Value::Object(entry.workspace_files_map.clone()),
            entry.track_sources_map.clone(),
        )
    })
}

#[must_use]
fn find_tail_mix_or_song_offset(source: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_str = false;
    let bytes = source.as_bytes();
    let mut i = 0usize;
    let mut first_tail: Option<usize> = None;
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
            b'\n' => {
                let ls = i + 1;
                if depth == 0 && ls < bytes.len() {
                    let trimmed = source[ls..].trim_start_matches([' ', '\t']);
                    let is_mix = trimmed
                        .strip_prefix("mix")
                        .is_some_and(|r| r.trim_start().starts_with('{'));
                    let is_song = trimmed
                        .strip_prefix("song")
                        .is_some_and(|r| r.trim_start().starts_with('{'));
                    if is_mix || is_song {
                        first_tail.get_or_insert(ls);
                    } else if first_tail.is_some()
                        && !trimmed.is_empty()
                        && !trimmed.starts_with("//")
                        && !trimmed.starts_with('\n')
                        && !trimmed.starts_with('\r')
                    {
                        first_tail = None;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    first_tail
}

#[must_use]
pub(super) fn serialize_lens_json_cached(
    source: &str,
    lens: &TonaDocumentLens,
) -> serde_json::Value {
    let Some(tail_byte) = find_tail_mix_or_song_offset(source).filter(|&b| b > 0) else {
        return crate::wasm_dtos::to_json_val(lens);
    };
    let tail_slice = &source[tail_byte..];
    if tail_slice.contains("->")
        || tail_slice.contains("VideoOut")
        || tail_slice.contains("sidechain")
    {
        return crate::wasm_dtos::to_json_val(lens);
    }
    let song_only_tail = tail_slice
        .trim_start_matches([' ', '\t', '\r', '\n'])
        .strip_prefix("song")
        .is_some_and(|r| r.trim_start().starts_with('{'))
        && !tail_slice.contains("\nmix ");
    let prefix_src = &source[..tail_byte];
    let prefix_lines_1idx = prefix_src.bytes().filter(|&b| b == b'\n').count();
    let cur_sem_prefix_len = lens
        .semantic_tokens
        .partition_point(|t| t.line <= prefix_lines_1idx);
    let cur_val_prefix_len = lens
        .in_code_values
        .partition_point(|v| v.span.end_byte <= tail_byte);
    let cur_mel_prefix_len = lens
        .melodic_sequences
        .partition_point(|m| m.array_span.end_byte <= tail_byte);
    let cur_drm_prefix_len = lens
        .drum_patterns
        .partition_point(|d| d.call_span.end_byte <= tail_byte);

    let hit_opt = LENS_JSON_CACHE.with(|cell| {
        let q = cell.borrow();
        let (found, exact_prefix) = if let Some(exact) = q.iter().rev().find(|e| {
            e.tail_byte == tail_byte
                && e.prefix_semantic_len == cur_sem_prefix_len
                && e.prefix_values_len == cur_val_prefix_len
                && e.prefix_source == prefix_src
        }) {
            (exact, true)
        } else {
            let ext = q.iter().rev().find(|e| {
                e.tail_byte < tail_byte
                    && e.prefix_semantic_len <= lens.semantic_tokens.len()
                    && e.prefix_values_len <= lens.in_code_values.len()
                    && e.prefix_melodic_len <= lens.melodic_sequences.len()
                    && e.prefix_drum_len <= lens.drum_patterns.len()
                    && prefix_src.starts_with(&e.prefix_source)
                    && prefix_src[e.prefix_source.len()..]
                        .trim_start()
                        .starts_with('#')
            })?;
            (ext, false)
        };
        let mut map = found.base_map.clone();
        let sem_split = found.prefix_semantic_len;
        let val_split = found.prefix_values_len;
        let mel_split = found.prefix_melodic_len;
        let drm_split = found.prefix_drum_len;
        let mut sem_vals = Vec::with_capacity(lens.semantic_tokens.len());
        sem_vals.extend_from_slice(&found.prefix_semantic_vals);
        for tok in &lens.semantic_tokens[sem_split..] {
            sem_vals.push(crate::wasm_dtos::to_json_val(tok));
        }
        let mut code_vals = Vec::with_capacity(lens.in_code_values.len());
        code_vals.extend_from_slice(&found.prefix_in_code_vals);
        for v in &lens.in_code_values[val_split..] {
            code_vals.push(crate::wasm_dtos::to_json_val(v));
        }
        if !exact_prefix {
            if lens.melodic_sequences.len() > mel_split {
                if let Some(serde_json::Value::Array(arr)) = map.get_mut("melodic_sequences") {
                    arr.truncate(mel_split);
                    for seq in &lens.melodic_sequences[mel_split..] {
                        arr.push(crate::wasm_dtos::to_json_val(seq));
                    }
                } else {
                    map.insert(
                        String::from("melodic_sequences"),
                        crate::wasm_dtos::to_json_val(&lens.melodic_sequences),
                    );
                }
            }
            if lens.drum_patterns.len() > drm_split {
                if let Some(serde_json::Value::Array(arr)) = map.get_mut("drum_patterns") {
                    arr.truncate(drm_split);
                    for pat in &lens.drum_patterns[drm_split..] {
                        arr.push(crate::wasm_dtos::to_json_val(pat));
                    }
                } else {
                    map.insert(
                        String::from("drum_patterns"),
                        crate::wasm_dtos::to_json_val(&lens.drum_patterns),
                    );
                }
            }
        }
        map.insert(
            String::from("sections"),
            crate::wasm_dtos::to_json_val(&lens.sections),
        );
        if !song_only_tail {
            map.insert(
                String::from("mix_rows"),
                crate::wasm_dtos::to_json_val(&lens.mix_rows),
            );
        }
        map.insert(String::from("bpm"), serde_json::Value::from(lens.bpm));
        map.insert(
            String::from("diagnostics"),
            crate::wasm_dtos::to_json_val(&lens.diagnostics),
        );
        map.insert(
            String::from("loop_region_beats"),
            crate::wasm_dtos::to_json_val(&lens.loop_region_beats),
        );
        map.insert(
            String::from("loop_enabled"),
            serde_json::Value::Bool(lens.loop_enabled),
        );
        map.insert(
            String::from("entry_beat"),
            serde_json::Value::from(lens.entry_beat),
        );
        map.insert(
            String::from("markers"),
            crate::wasm_dtos::to_json_val(&lens.markers),
        );
        map.insert(
            String::from("semantic_tokens"),
            serde_json::Value::Array(sem_vals),
        );
        map.insert(
            String::from("in_code_values"),
            serde_json::Value::Array(code_vals),
        );
        Some(serde_json::Value::Object(map))
    });
    if let Some(hit_val) = hit_opt {
        return hit_val;
    }

    let full_val = crate::wasm_dtos::to_json_val(lens);
    if let serde_json::Value::Object(mut base_map) = full_val {
        let mut sem_arr = match base_map.remove("semantic_tokens") {
            Some(serde_json::Value::Array(arr)) => arr,
            _ => Vec::new(),
        };
        let tail_sem = if cur_sem_prefix_len < sem_arr.len() {
            sem_arr.split_off(cur_sem_prefix_len)
        } else {
            Vec::new()
        };
        let mut val_arr = match base_map.remove("in_code_values") {
            Some(serde_json::Value::Array(arr)) => arr,
            _ => Vec::new(),
        };
        let tail_vals = if cur_val_prefix_len < val_arr.len() {
            val_arr.split_off(cur_val_prefix_len)
        } else {
            Vec::new()
        };
        let (mut ret_map, mut full_sem_vals, mut full_code_vals) = LENS_JSON_CACHE.with(|cell| {
            let mut q = cell.borrow_mut();
            q.retain(|e| e.prefix_source != prefix_src);
            if q.len() >= LENS_JSON_CACHE_SLOTS {
                q.pop_front();
            }
            q.push_back(CachedPrefixLensJson {
                prefix_source: String::from(prefix_src),
                tail_byte,
                prefix_semantic_len: cur_sem_prefix_len,
                prefix_values_len: cur_val_prefix_len,
                prefix_melodic_len: cur_mel_prefix_len,
                prefix_drum_len: cur_drm_prefix_len,
                base_map,
                prefix_semantic_vals: sem_arr,
                prefix_in_code_vals: val_arr,
            });
            q.back().map_or_else(
                || (serde_json::Map::new(), Vec::new(), Vec::new()),
                |e| {
                    let mut sv = Vec::with_capacity(e.prefix_semantic_vals.len() + tail_sem.len());
                    sv.extend_from_slice(&e.prefix_semantic_vals);
                    let mut cv = Vec::with_capacity(e.prefix_in_code_vals.len() + tail_vals.len());
                    cv.extend_from_slice(&e.prefix_in_code_vals);
                    (e.base_map.clone(), sv, cv)
                },
            )
        });
        full_sem_vals.extend(tail_sem);
        full_code_vals.extend(tail_vals);
        ret_map.insert(
            String::from("semantic_tokens"),
            serde_json::Value::Array(full_sem_vals),
        );
        ret_map.insert(
            String::from("in_code_values"),
            serde_json::Value::Array(full_code_vals),
        );
        return serde_json::Value::Object(ret_map);
    }
    full_val
}

fn partition_song_tail_lines(tail: &str) -> (Vec<String>, BTreeMap<String, Vec<String>>) {
    let mut globals = Vec::new();
    let mut by_track: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in tail.lines() {
        let t = line.trim();
        if t.is_empty() || t == "{" || t == "}" || t.starts_with("song") || t.starts_with("//") {
            continue;
        }
        let first = t.split_whitespace().next().unwrap_or("");
        if first.starts_with('#')
            || first.as_bytes().first().is_some_and(u8::is_ascii_digit)
            || matches!(first, "loop" | "marker" | "entry" | "bpm" | "meter")
            || first.contains('.')
        {
            globals.push(String::from(t));
        } else {
            by_track
                .entry(first.to_ascii_lowercase())
                .or_default()
                .push(String::from(t));
        }
    }
    (globals, by_track)
}

#[must_use]
pub(super) fn build_arrangement_clips_map_cached(
    track_names: &[String],
    source: &str,
    lens: &TonaDocumentLens,
    compiled_graph: Option<&CompiledGraph>,
    maybe_song_block: Option<&SongBlock>,
    sample_bank: &BTreeMap<String, SampleBuffer>,
    sample_bank_generation: u64,
) -> serde_json::Map<String, serde_json::Value> {
    let song_tail_opt = find_tail_mix_or_song_offset(source).filter(|&off| {
        off > 0
            && source[off..]
                .trim_start_matches([' ', '\t'])
                .strip_prefix("song")
                .is_some_and(|r| r.trim_start().starts_with('{'))
    });

    if let Some(song_off) = song_tail_opt {
        let prefix = &source[..song_off];
        let (globals, by_track_rows) = partition_song_tail_lines(&source[song_off..]);

        let dirty_opt = ARRANGEMENT_CLIPS_JSON_CACHE.with(|cell| {
            let borrow = cell.borrow();
            let prev = borrow.as_ref()?;
            let appended_sec_only = prefix != prev.prefix_source
                && prefix.starts_with(&prev.prefix_source)
                && prefix[prev.prefix_source.len()..]
                    .trim_start()
                    .starts_with('#');
            if prev.sample_bank_generation != sample_bank_generation
                || prev.global_song_lines != globals
                || (prev.prefix_source != prefix && !appended_sec_only)
            {
                return None;
            }
            let appended_tail = if appended_sec_only {
                &prefix[prev.prefix_source.len()..]
            } else {
                ""
            };
            let mut dirty_names = Vec::new();
            for tname in track_names {
                let low = tname.to_ascii_lowercase();
                let same_rows = prev.by_track_rows.get(&low) == by_track_rows.get(&low);
                let in_appended = !appended_tail.is_empty() && appended_tail.contains(&low);
                if in_appended || !same_rows || !prev.by_track_json.contains_key(tname) {
                    dirty_names.push(tname.clone());
                }
            }
            Some(dirty_names)
        });

        if let Some(dirty_names) = dirty_opt {
            let derived = if dirty_names.is_empty() {
                Vec::new()
            } else {
                tonalang::ffi_clip_derivation::extract_all_tracks_clips_from_source_with_samples(
                    &dirty_names,
                    source,
                    lens,
                    compiled_graph,
                    maybe_song_block,
                    |key| sample_bank.get(key),
                )
            };
            let update_res = ARRANGEMENT_CLIPS_JSON_CACHE.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let Some(entry) = borrow.as_mut() else {
                    return Err(by_track_rows);
                };
                entry.prefix_source = String::from(prefix);
                entry.by_track_rows = by_track_rows;
                entry.by_track_json.retain(|k, _| track_names.contains(k));
                for (tname, clips) in derived {
                    entry
                        .by_track_json
                        .insert(tname, crate::wasm_dtos::to_json_val(&clips));
                }
                Ok(entry.by_track_json.clone())
            });
            let by_track_rows = match update_res {
                Ok(updated) => return updated,
                Err(rows) => rows,
            };
            let all =
                tonalang::ffi_clip_derivation::extract_all_tracks_clips_from_source_with_samples(
                    track_names,
                    source,
                    lens,
                    compiled_graph,
                    maybe_song_block,
                    |key| sample_bank.get(key),
                );
            let mut out_map = serde_json::Map::with_capacity(all.len());
            for (tname, clips) in all {
                out_map.insert(tname, crate::wasm_dtos::to_json_val(&clips));
            }
            return ARRANGEMENT_CLIPS_JSON_CACHE.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let entry = borrow.insert(CachedArrangementClipsJson {
                    prefix_source: String::from(prefix),
                    sample_bank_generation,
                    global_song_lines: globals,
                    by_track_rows,
                    by_track_json: out_map,
                });
                entry.by_track_json.clone()
            });
        }

        let all = tonalang::ffi_clip_derivation::extract_all_tracks_clips_from_source_with_samples(
            track_names,
            source,
            lens,
            compiled_graph,
            maybe_song_block,
            |key| sample_bank.get(key),
        );
        let mut out_map = serde_json::Map::with_capacity(all.len());
        for (tname, clips) in all {
            out_map.insert(tname, crate::wasm_dtos::to_json_val(&clips));
        }
        return ARRANGEMENT_CLIPS_JSON_CACHE.with(|cell| {
            let mut borrow = cell.borrow_mut();
            let entry = borrow.insert(CachedArrangementClipsJson {
                prefix_source: String::from(prefix),
                sample_bank_generation,
                global_song_lines: globals,
                by_track_rows,
                by_track_json: out_map,
            });
            entry.by_track_json.clone()
        });
    }

    let all = tonalang::ffi_clip_derivation::extract_all_tracks_clips_from_source_with_samples(
        track_names,
        source,
        lens,
        compiled_graph,
        maybe_song_block,
        |key| sample_bank.get(key),
    );
    let mut out_map = serde_json::Map::with_capacity(all.len());
    for (tname, clips) in all {
        out_map.insert(tname, crate::wasm_dtos::to_json_val(&clips));
    }
    out_map
}
