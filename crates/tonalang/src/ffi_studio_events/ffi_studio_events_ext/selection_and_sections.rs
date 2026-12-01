//! Multi-clip selection (`DeleteSelection`, `CutSelection`, `PasteSelection`), extended clip
//! events (`PasteArrangementClip`, `SetClipColor`, `RenameArrangementClip`), and Section CRUD
//! domain events (`[P0-8]` & `[P0-9]`).

use serde::{Deserialize, Serialize};

use crate::{
    ffi::{StudioBridgeResponse, StudioInnerState},
    ffi_studio_state::{
        HybridSyncChannelKind, StudioDomainEvent, apply_ui_intent_source_and_persist,
        record_mutation_and_persist, snapshot_document_and_studio_response,
    },
    ffi_workspace_ext::resolve_script_track_ident,
    lens::{
        TonaDocumentLens, add_section_in_script, delete_section_in_script, duplicate_section,
        extract_document_lens_arc, rename_section_in_script, reorder_sections,
        resize_section_beats,
        workspace::{
            LensMeterMap, SongClipMutation,
            clip_resolution::{SongTrackRef, resolve_song_track_clips_with_meter},
            extract_source_beats_per_bar,
        },
    },
};

/// Automation breakpoint tuple supporting both 2-element `[beat, value]`
/// and 3-element `[beat, value, curve_tag]` JSON payloads.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TouchAutomationPointInput {
    WithCurve(f64, f64, Option<String>),
    Pair(f64, f64),
}

/// Time-range slice selecting audio from a recorded take during multi-take comping (`M39.4`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompTakeSegmentInput {
    #[serde(default)]
    pub take_path: String,
    #[serde(default)]
    pub take_id: Option<String>,
    #[serde(default)]
    pub start_beat: f64,
    #[serde(default)]
    pub end_beat: f64,
    #[serde(default, alias = "sample_offset_beats")]
    pub source_offset_beats: f64,
}

/// Specification for placing one audio stem onto the song timeline via FFI (`M39.3`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioStemPlacementInput {
    #[serde(default, alias = "sample_name")]
    pub sample_path: String,
    #[serde(default, alias = "dur_beats")]
    pub duration_beats: Option<f64>,
    #[serde(default, alias = "bpm")]
    pub clip_bpm: Option<f64>,
    #[serde(default, alias = "track_id")]
    pub target_track: Option<String>,
}

pub const fn default_1_u32() -> u32 {
    1
}
pub const fn default_4_f64() -> f64 {
    4.0
}
pub const fn default_05_f64() -> f64 {
    0.5
}
pub const fn default_2_f64() -> f64 {
    2.0
}
pub const fn default_4_f32() -> f32 {
    4.0
}
pub const fn default_4_u8() -> u8 {
    4
}
pub const fn default_100_u32() -> u32 {
    100
}
pub const fn default_16_usize() -> usize {
    16
}
pub const fn default_1_f64() -> f64 {
    1.0
}
pub const fn default_5200_f64() -> f64 {
    5200.0
}
pub const fn default_035_f64() -> f64 {
    0.35
}

/// One item in a multi-clip timeline selection gesture (`DeleteSelection` / `CutSelection` / `PasteSelection`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ClipSelectionItemDto {
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub clip_id: String,
    #[serde(default)]
    pub target_track_id: Option<String>,
    #[serde(default)]
    pub target_beat: Option<f64>,
}

/// Payload for `"paste_arrangement_clip"` domain event.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PasteArrangementClipInput {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub clip_id: String,
    #[serde(default, alias = "paste_bar")]
    pub new_start_bar: Option<f64>,
    #[serde(default)]
    pub target_track_id: Option<String>,
}

/// Payload for `"set_clip_color"` domain event.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetClipColorInput {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub clip_id: String,
    #[serde(default, alias = "color", alias = "color_tag")]
    pub color_hex: String,
}

/// Payload for `"rename_arrangement_clip"` domain event.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameArrangementClipInput {
    #[serde(default)]
    pub track_id: String,
    #[serde(default)]
    pub clip_id: String,
    #[serde(default, alias = "name", alias = "label")]
    pub new_name: String,
}

/// Payload for `"add_section"` domain event.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AddSectionEventInput {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub section_name: Option<String>,
    #[serde(default)]
    pub length_bars: Option<f64>,
    #[serde(default, alias = "new_duration_beats")]
    pub duration_beats: Option<f64>,
}

/// Payload for `"rename_section"` domain event.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameSectionEventInput {
    #[serde(default, alias = "section_index")]
    pub section_idx: Option<usize>,
    #[serde(default)]
    pub section_name: Option<String>,
    #[serde(default)]
    pub old_name: Option<String>,
    #[serde(default, alias = "name")]
    pub new_name: String,
}

/// Payload for `"delete_section"` domain event.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteSectionEventInput {
    #[serde(default, alias = "section_index")]
    pub section_idx: Option<usize>,
    #[serde(default)]
    pub section_name: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

/// Payload for `"resize_section"` domain event.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ResizeSectionEventInput {
    #[serde(default, alias = "section_index")]
    pub section_idx: Option<usize>,
    #[serde(default)]
    pub section_name: Option<String>,
    #[serde(default, alias = "duration_beats")]
    pub new_duration_beats: Option<f64>,
    #[serde(default, alias = "length_bars")]
    pub new_length_bars: Option<f64>,
}

/// Payload for `"duplicate_section"` domain event.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateSectionEventInput {
    #[serde(default, alias = "section_index")]
    pub section_idx: Option<usize>,
    #[serde(default)]
    pub section_name: Option<String>,
    #[serde(default)]
    pub new_name: Option<String>,
}

/// Payload for `"reorder_sections"` domain event.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReorderSectionsEventInput {
    #[serde(default, alias = "from_index")]
    pub from_idx: usize,
    #[serde(default, alias = "to_index")]
    pub to_idx: usize,
}

fn find_clip_owner_and_start(
    source: &str,
    lens: &TonaDocumentLens,
    cid: &str,
    fallback_tid: Option<&str>,
) -> Option<(String, f64)> {
    let bpb = extract_source_beats_per_bar(source).max(0.25);
    let prog = crate::parser::parse_script_lenient(source);
    let maybe_sb = prog.body.iter().find_map(|s| match s {
        crate::types::Statement::Song(b) => Some(b),
        _ => None,
    });
    if let Some(sb) = maybe_sb {
        let meter_map = LensMeterMap::from_rows(&sb.rows, bpb);
        for inst in &lens.instruments {
            let tref = SongTrackRef {
                track_id: &inst.instrument_id,
                ident: &inst.instrument_id,
            };
            if let Some(found) =
                resolve_song_track_clips_with_meter(&sb.rows, tref, lens, &meter_map)
                    .into_iter()
                    .find(|c| c.clip_id.eq_ignore_ascii_case(cid))
            {
                return Some((inst.instrument_id.clone(), found.start_beat));
            }
        }
    }
    for sec in &lens.sections {
        for inst in &lens.instruments {
            let candidate = format!("{}_{}", inst.instrument_id, sec.name.to_ascii_lowercase());
            if candidate.eq_ignore_ascii_case(cid) {
                return Some((inst.instrument_id.clone(), sec.start_beat));
            }
        }
    }
    fallback_tid
        .filter(|t| !t.trim().is_empty())
        .map(|t| (resolve_script_track_ident(t, lens), 0.0))
}

fn collect_all_requested_ids(clip_id: Option<String>, mut clip_ids: Vec<String>) -> Vec<String> {
    if let Some(single) = clip_id.filter(|s| !s.trim().is_empty())
        && !clip_ids.iter().any(|c| c.eq_ignore_ascii_case(&single))
    {
        clip_ids.insert(0, single);
    }
    clip_ids
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .collect()
}

pub fn handle_delete_or_cut_selection(
    state: &mut StudioInnerState,
    track_id: Option<String>,
    clip_id: Option<String>,
    clip_ids: Vec<String>,
    items: Vec<ClipSelectionItemDto>,
) -> StudioBridgeResponse {
    let mut working = state.source.clone();
    let mut any_changed = false;

    let initial_lens = extract_document_lens_arc(&working);
    let mut specs: Vec<crate::lens::workspace::BatchedClipMutationSpec> = Vec::new();

    if items.is_empty() {
        let mut all_ids = collect_all_requested_ids(clip_id, clip_ids);
        if all_ids.is_empty()
            && let Some(tid) = track_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or(state.active_track_id.as_deref())
        {
            let ident = resolve_script_track_ident(tid, &initial_lens);
            all_ids.push(format!("{ident}_clip"));
        }
        for cid in all_ids {
            if let Some((owner_ident, _)) =
                find_clip_owner_and_start(&working, &initial_lens, &cid, track_id.as_deref())
            {
                specs.push(crate::lens::workspace::BatchedClipMutationSpec::new(
                    owner_ident,
                    cid,
                    SongClipMutation::Delete,
                ));
            }
        }
    } else {
        for item in items {
            if item.clip_id.trim().is_empty() {
                continue;
            }
            if let Some((owner_ident, _)) = find_clip_owner_and_start(
                &working,
                &initial_lens,
                &item.clip_id,
                item.track_id.as_deref().or(track_id.as_deref()),
            ) {
                specs.push(crate::lens::workspace::BatchedClipMutationSpec::new(
                    owner_ident,
                    item.clip_id,
                    SongClipMutation::Delete,
                ));
            }
        }
    }

    match crate::lens::workspace::apply_batched_song_clip_mutations_to_source(
        &working,
        &specs,
        &initial_lens,
        true,
    ) {
        Ok(outcome) if outcome.applied_count > 0 => {
            working = outcome.new_source;
            any_changed = true;
        }
        Ok(_) => {}
        Err(err) => {
            tracing::debug!(error = %err, "Batched DeleteSelection skipped");
        }
    }

    if any_changed {
        return apply_ui_intent_source_and_persist(state, working, true, "Delete selection");
    }
    record_mutation_and_persist(
        state,
        "Delete selection",
        HybridSyncChannelKind::JjTreeAndCasKeyframe,
    );
    snapshot_document_and_studio_response(state)
}

/// Single entry in a `batch_clip_mutations` multi-clip move/trim/paste/delete request (`M40.8`).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct BatchClipMutationItemDto {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub track_id: String,
    #[serde(
        default,
        deserialize_with = "crate::ffi_studio_state::deserialize_string_or_number"
    )]
    pub clip_id: String,
    #[serde(default)]
    pub target_track_id: Option<String>,
    #[serde(default)]
    pub new_start_bar: Option<f64>,
    #[serde(default)]
    pub new_length_bars: Option<f64>,
    #[serde(default)]
    pub split_bar: Option<f64>,
    #[serde(default)]
    pub muted: Option<bool>,
}

/// Applies multiple move/trim/paste/delete clip edits in a single AST/format/compile/undo pass (`M40.8`).
pub fn handle_batch_clip_mutations(
    state: &mut StudioInnerState,
    mutations: Vec<BatchClipMutationItemDto>,
) -> StudioBridgeResponse {
    if mutations.is_empty() {
        return snapshot_document_and_studio_response(state);
    }
    let lens = extract_document_lens_arc(&state.source);
    let mut specs = Vec::with_capacity(mutations.len());
    for item in mutations {
        if item.clip_id.trim().is_empty() {
            continue;
        }
        let owner = if item.track_id.trim().is_empty() {
            match find_clip_owner_and_start(&state.source, &lens, &item.clip_id, None) {
                Some((id, _)) => id,
                None => continue,
            }
        } else {
            resolve_script_track_ident(&item.track_id, &lens)
        };
        let dest = item
            .target_track_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|t| resolve_script_track_ident(t, &lens));
        let mutation = match item.kind.trim() {
            "move" => SongClipMutation::Move {
                new_start_bar: item.new_start_bar.unwrap_or(1.0),
                target_track_id: dest,
            },
            "trim" => SongClipMutation::Trim {
                new_start_bar: item.new_start_bar.unwrap_or(1.0),
                new_length_bars: item.new_length_bars.unwrap_or(1.0),
            },
            "delete" => SongClipMutation::Delete,
            "paste" => SongClipMutation::Paste {
                new_start_bar: item.new_start_bar,
                target_track_id: dest,
            },
            "duplicate" => SongClipMutation::Duplicate,
            "split" => SongClipMutation::Split {
                split_bar: item.split_bar.unwrap_or(2.0),
            },
            "mute" => SongClipMutation::Mute {
                muted: !matches!(item.muted, Some(false)),
            },
            _ => continue,
        };
        specs.push(crate::lens::workspace::BatchedClipMutationSpec::new(
            owner,
            item.clip_id,
            mutation,
        ));
    }
    if specs.is_empty() {
        return snapshot_document_and_studio_response(state);
    }
    match crate::lens::workspace::apply_batched_song_clip_mutations_to_source(
        &state.source,
        &specs,
        &lens,
        true,
    ) {
        Ok(outcome) if outcome.applied_count > 0 && outcome.new_source != state.source => {
            apply_ui_intent_source_and_persist(
                state,
                outcome.new_source,
                true,
                "Batched arrangement clip edit",
            )
        }
        Ok(_) => snapshot_document_and_studio_response(state),
        Err(err) => {
            tracing::warn!(error = %err, "handle_batch_clip_mutations rejected batch");
            snapshot_document_and_studio_response(state)
        }
    }
}

pub fn handle_paste_selection(
    state: &mut StudioInnerState,
    track_id: Option<String>,
    clip_id: Option<String>,
    clip_ids: Vec<String>,
    target_beat: Option<f64>,
    items: Vec<ClipSelectionItemDto>,
) -> StudioBridgeResponse {
    let mut working = state.source.clone();
    let bpb = extract_source_beats_per_bar(&working).max(0.25);
    let mut any_changed = false;

    let initial_lens = extract_document_lens_arc(&working);
    let mut specs: Vec<crate::lens::workspace::BatchedClipMutationSpec> = Vec::new();

    if items.is_empty() {
        let mut all_ids = collect_all_requested_ids(clip_id, clip_ids);
        if all_ids.is_empty()
            && let Some(tid) = track_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or(state.active_track_id.as_deref())
        {
            let ident = resolve_script_track_ident(tid, &initial_lens);
            all_ids.push(format!("{ident}_clip"));
        }
        let mut resolved_plan: Vec<(String, String, f64)> = Vec::new();
        for cid in &all_ids {
            if let Some((owner_ident, orig_start)) =
                find_clip_owner_and_start(&working, &initial_lens, cid, track_id.as_deref())
            {
                resolved_plan.push((cid.clone(), owner_ident, orig_start));
            }
        }
        let min_start = resolved_plan
            .iter()
            .map(|(_, _, s)| *s)
            .fold(f64::INFINITY, f64::min);
        let safe_min = if min_start.is_finite() {
            min_start
        } else {
            0.0
        };
        let explicit_dest = track_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|t| resolve_script_track_ident(t, &initial_lens));

        for (cid, owner_ident, orig_start) in resolved_plan {
            let new_start_bar = target_beat.map(|base_b| {
                let beat = base_b.max(0.0) + (orig_start - safe_min).max(0.0);
                1.0 + (beat / bpb)
            });
            specs.push(crate::lens::workspace::BatchedClipMutationSpec::new(
                owner_ident,
                cid,
                SongClipMutation::Paste {
                    new_start_bar,
                    target_track_id: explicit_dest.clone(),
                },
            ));
        }
    } else {
        for item in items {
            if item.clip_id.trim().is_empty() {
                continue;
            }
            let Some((owner_ident, _)) = find_clip_owner_and_start(
                &working,
                &initial_lens,
                &item.clip_id,
                item.track_id.as_deref(),
            ) else {
                continue;
            };
            let dest_opt = item
                .target_track_id
                .as_deref()
                .or(track_id.as_deref())
                .filter(|s| !s.trim().is_empty())
                .map(|t| resolve_script_track_ident(t, &initial_lens));
            let new_start_bar = item
                .target_beat
                .or(target_beat)
                .map(|b| 1.0 + (b.max(0.0) / bpb));
            specs.push(crate::lens::workspace::BatchedClipMutationSpec::new(
                owner_ident,
                item.clip_id,
                SongClipMutation::Paste {
                    new_start_bar,
                    target_track_id: dest_opt,
                },
            ));
        }
    }

    match crate::lens::workspace::apply_batched_song_clip_mutations_to_source(
        &working,
        &specs,
        &initial_lens,
        true,
    ) {
        Ok(outcome) if outcome.applied_count > 0 => {
            working = outcome.new_source;
            any_changed = true;
        }
        Ok(_) => {}
        Err(err) => {
            tracing::debug!(error = %err, "Batched PasteSelection skipped");
        }
    }

    if any_changed {
        return apply_ui_intent_source_and_persist(state, working, true, "Paste selection");
    }
    record_mutation_and_persist(
        state,
        "Paste selection",
        HybridSyncChannelKind::JjTreeAndCasKeyframe,
    );
    snapshot_document_and_studio_response(state)
}

pub fn try_handle_section_domain_event(
    state: &mut StudioInnerState,
    event: &StudioDomainEvent,
) -> Option<StudioBridgeResponse> {
    const DEFAULT_SECTION_IDX: usize = 0;
    let apply_res = |state: &mut StudioInnerState,
                     res: Result<crate::lens::SurgicalEditResult, String>,
                     desc: &str| match res {
        Ok(edit) => apply_ui_intent_source_and_persist(state, edit.new_source, true, desc),
        Err(message) => StudioBridgeResponse::Error { message },
    };

    match event {
        StudioDomainEvent::AddSection(input) => {
            let name = input
                .name
                .as_deref()
                .or(input.section_name.as_deref())
                .unwrap_or("section");
            let bpb = extract_source_beats_per_bar(&state.source).max(0.25);
            let length_bars = input
                .length_bars
                .or_else(|| input.duration_beats.map(|b| (b / bpb).max(0.25)))
                .unwrap_or(4.0);
            Some(apply_res(
                state,
                add_section_in_script(&state.source, name, length_bars),
                "Add section",
            ))
        }
        StudioDomainEvent::RenameSection(input) => {
            let query = input
                .old_name
                .clone()
                .or_else(|| input.section_name.clone())
                .or_else(|| input.section_idx.map(|i| i.to_string()))
                .unwrap_or_else(|| String::from("0"));
            Some(apply_res(
                state,
                rename_section_in_script(&state.source, &query, &input.new_name),
                "Rename section",
            ))
        }
        StudioDomainEvent::DeleteSection(input) => {
            let query = input
                .section_name
                .clone()
                .or_else(|| input.name.clone())
                .or_else(|| input.section_idx.map(|i| i.to_string()))
                .unwrap_or_else(|| String::from("0"));
            Some(apply_res(
                state,
                delete_section_in_script(&state.source, &query),
                "Delete section",
            ))
        }
        StudioDomainEvent::ResizeSection(input) => {
            let idx =
                input
                    .section_idx
                    .or_else(|| {
                        let target = input
                            .section_name
                            .as_deref()?
                            .trim()
                            .trim_start_matches('#');
                        state.lens.sections.iter().position(|s| {
                            s.name.trim_start_matches('#').eq_ignore_ascii_case(target)
                        })
                    })
                    .unwrap_or(DEFAULT_SECTION_IDX);
            let bpb = extract_source_beats_per_bar(&state.source).max(0.25);
            let beats = input
                .new_duration_beats
                .or_else(|| input.new_length_bars.map(|bars| bars * bpb))
                .unwrap_or(4.0 * bpb);
            Some(apply_res(
                state,
                resize_section_beats(&state.source, idx, beats),
                "Resize section",
            ))
        }
        StudioDomainEvent::DuplicateSection(input) => {
            let idx =
                input
                    .section_idx
                    .or_else(|| {
                        let target = input
                            .section_name
                            .as_deref()?
                            .trim()
                            .trim_start_matches('#');
                        state.lens.sections.iter().position(|s| {
                            s.name.trim_start_matches('#').eq_ignore_ascii_case(target)
                        })
                    })
                    .unwrap_or(DEFAULT_SECTION_IDX);
            let default_copy = state.lens.sections.get(idx).map_or_else(
                || String::from("section_copy"),
                |s| format!("{}_copy", s.name),
            );
            let new_name = input.new_name.as_deref().unwrap_or(&default_copy);
            Some(apply_res(
                state,
                duplicate_section(&state.source, idx, new_name),
                "Duplicate section",
            ))
        }
        StudioDomainEvent::ReorderSections(input) => Some(apply_res(
            state,
            reorder_sections(&state.source, input.from_idx, input.to_idx),
            "Reorder sections",
        )),
        _ => None,
    }
}

pub fn update_live_block_launch_in_source(source: &str, raw_quantize: &str) -> String {
    let lower = raw_quantize.trim().to_ascii_lowercase();
    let dur = match lower.as_str() {
        "0" | "none" | "immediate" | "0.beats" | "0beats" => "0",
        "1/16" | "0.25.beats" | "0.25beats" => "0.25beats",
        "1/4" | "1.beat" | "1.0.beats" | "1beat" | "1beats" => "1beat",
        "2 bars" | "2.bars" | "2bars" | "8.beats" | "8.0.beats" | "8beats" => "2bars",
        "4 bars" | "4.bars" | "4bars" | "16.beats" | "16.0.beats" | "16beats" => "4bars",
        _ => "1bar",
    };
    let mut in_live = false;
    let mut replaced = false;
    let mut lines: Vec<String> = Vec::new();
    for line in source.lines() {
        let t = line.trim();
        if (t.starts_with("live") || t.starts_with("perform")) && t.ends_with('{') {
            in_live = true;
            lines.push(String::from(line));
            continue;
        }
        if in_live && t == "}" {
            if !replaced {
                lines.push(format!("    launch: {dur}"));
                replaced = true;
            }
            in_live = false;
            lines.push(String::from(line));
            continue;
        }
        if in_live && t.starts_with("launch:") {
            lines.push(format!("    launch: {dur}"));
            replaced = true;
            continue;
        }
        lines.push(String::from(line));
    }
    if !replaced {
        return String::from(source);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    crate::formatter::format_script(&out)
}
