mod device_preset_and_bypass;
pub(crate) mod ffi_studio_events_ext;
pub(crate) mod jj_dispatch;
mod take_recording;

pub use ffi_studio_events_ext::{
    AddSectionEventInput, ClipSelectionItemDto, DeleteSectionEventInput,
    DuplicateSectionEventInput, PasteArrangementClipInput, RenameArrangementClipInput,
    RenameSectionEventInput, ReorderSectionsEventInput, ResizeSectionEventInput, SetClipColorInput,
};
pub(crate) use jj_dispatch::commit_jj_mutation_response;
use serde::{Deserialize, Serialize};
pub(crate) use take_recording::push_take_input_pcm;
pub use take_recording::{TAKE_INPUT_PCM_SENTINEL, push_take_input_pcm_to_studio};

use crate::{
    collab::compute_sha256_hex,
    ffi::{DEFAULT_STEP_FRAMES, StudioBridgeResponse, StudioInnerState},
    ffi_studio_state::{
        HybridSyncChannelKind, StudioArrangementClipState, StudioCommentPinState,
        StudioCommentReplyState, StudioDomainEvent, StudioProjectMetadata, StudioTempoNodeState,
        StudioTrackMixState, record_mutation_and_persist, snapshot_document_and_studio_response,
    },
    ffi_workspace_ext::{
        ensure_track_clips_populated_for_source, handle_reset_project_to_starter,
        resolve_script_track_ident,
    },
};

fn find_clip_mut<'a>(
    metadata: &'a mut StudioProjectMetadata,
    track_id: &str,
    clip_id: &str,
    source: &str,
    lens: &crate::lens::TonaDocumentLens,
) -> Option<&'a mut StudioArrangementClipState> {
    ensure_track_clips_populated_for_source(metadata, track_id, source, lens);
    metadata
        .arrangement_clips
        .get_mut(track_id)?
        .iter_mut()
        .find(|c| c.clip_id == clip_id)
}

fn normalize_curve_tag(curve: &str) -> &str {
    match curve.trim().trim_start_matches('#') {
        "sCurve" | "s_curve" | "scurve" | "s-curve" | "smooth" | "sineLfo" | "sine" => "smooth",
        "linear" | "lin" => "lin",
        "exponential" | "exp" => "exp",
        "holdStep" | "hold" | "instant" | "step" => "step",
        other => other,
    }
}

use crate::lens::workspace::{update_song_automation_lane, update_song_automation_lane_at_index};

struct EventMutationPlan {
    candidate_source: Option<String>,
    description: String,
    sync_channel: HybridSyncChannelKind,
}

pub(crate) fn read_cas_sample_bytes_from_storage(
    storage_dir: &std::path::Path,
    alias: &str,
    sha256_hex: &str,
) -> Option<Vec<u8>> {
    let mut candidates = vec![storage_dir.join(alias)];
    if sha256_hex.len() >= 2 {
        candidates.push(storage_dir.join(format!(
            "{}/{}/{sha256_hex}.wav",
            audio_engine::engine::input_capture::SAMPLES_CAS_PREFIX,
            &sha256_hex[..2]
        )));
    }
    if !sha256_hex.is_empty() {
        candidates.push(storage_dir.join("assets").join("cas").join(sha256_hex));
    }
    for path in candidates {
        match std::fs::read(&path) {
            Ok(bytes) => return Some(bytes),
            Err(err) => {
                tracing::debug!(
                    alias = %alias,
                    path = %path.display(),
                    error = %err,
                    "CAS sample candidate not found"
                );
            }
        }
    }
    None
}

pub(crate) fn hydrate_missing_cas_samples_into_runtime(state: &mut StudioInnerState) {
    let missing_aliases: Vec<(String, String)> = state
        .metadata
        .sample_cas_refs
        .iter()
        .filter(|(alias, _)| {
            let low = alias.trim().replace('\\', "/").to_lowercase();
            !state.runtime.sample_bank.contains_key(alias.as_str())
                && !state.runtime.sample_bank.contains_key(low.as_str())
        })
        .map(|(alias, sha)| (alias.clone(), sha.clone()))
        .collect();
    for (alias, sha) in missing_aliases {
        if let Some(bytes) = read_cas_sample_bytes_from_storage(&state.storage_dir, &alias, &sha) {
            match crate::ffi_offline_render::decode_wav_bytes_to_sample_buffer(&bytes) {
                Ok(decoded_buf) => {
                    crate::evaluator::bounce::insert_sample_with_aliases(
                        &mut |key, buf| {
                            state.runtime.sample_bank.insert(key, buf);
                        },
                        &alias,
                        &decoded_buf,
                    );
                }
                Err(err) => {
                    tracing::debug!(alias = %alias, error = %err, "Skipping undecodable CAS sample alias");
                }
            }
        }
    }
}

fn validate_candidate_for_state(
    state: &mut StudioInnerState,
    formatted: &str,
) -> Result<crate::CompileResult, String> {
    hydrate_missing_cas_samples_into_runtime(state);
    let sample_keys: Vec<String> = state.runtime.sample_bank.keys().cloned().collect();
    crate::ffi_workspace_ext::validate_ui_intent_candidate_source_with_samples(
        formatted,
        Some(&state.storage_dir),
        &sample_keys,
    )
}

fn apply_authoritative_source_mutation(
    state: &mut StudioInnerState,
    candidate_source: String,
    description: &str,
    sync_clips: bool,
    single_lane: Option<&str>,
) {
    let before_files = if state.workspace_files.is_empty() {
        crate::lens::workspace_files_from_source(&state.source)
    } else {
        state.workspace_files.clone()
    };
    let formatted = crate::formatter::format_script(&candidate_source);
    let compile_res = match validate_candidate_for_state(state, &formatted) {
        Ok(compile_res) => compile_res,
        Err(reason) => {
            tracing::warn!("Rejecting invalid UI mutation source: {reason}");
            return;
        }
    };
    let normalized_source = formatted;
    state.redo_stack.clear();
    state.source = normalized_source;
    state.workspace.master_source.clone_from(&state.source);
    state.revision += 1;
    state.sha256_hex = compute_sha256_hex(&state.source);
    state.lens =
        crate::lens::extract_document_lens_with_compile_result(&state.source, &compile_res);
    state.holding_last_known_good = false;
    state.active_diagnostics.clear();
    state.last_known_good_source.clone_from(&state.source);
    state.last_known_good_rev = state.revision;
    state.last_known_good_lens_json =
        crate::ffi_studio_state::serialize_document_lens_json(&state.lens);
    if let Some(graph) = compile_res.graph {
        crate::ffi::ffi_collab_dispatch::runtime_and_style::flush_pending_note_offs(state);
        state.runtime.load_graph(graph, true);
        crate::ffi::ffi_collab_dispatch::runtime_and_style::sync_live_mixer_solo_and_mute(state);
        crate::ffi::ffi_collab_dispatch::runtime_and_style::step_studio_live_block(
            state,
            DEFAULT_STEP_FRAMES,
        );
    }
    if sync_clips {
        crate::ffi_workspace_ext::sync_arrangement_clips_from_source(
            &mut state.metadata,
            &state.source,
            &state.lens,
        );
    }
    crate::ffi_workspace_ext::sync_workspace_track_stems_from_source(
        &mut state.workspace,
        &mut state.metadata,
        &state.source,
        &state.lens,
    );
    ffi_studio_events_ext::reconcile_event_workspace_files(state, &before_files, single_lane);
    if let Some(ref hash) = state.active_session_hash {
        state
            .collab_manager
            .sync_authoritative_source(hash, &state.source, description);
    }
}

fn handle_timeline_clip_event(
    state: &mut StudioInnerState,
    event: StudioDomainEvent,
) -> StudioBridgeResponse {
    let event = ffi_studio_events_ext::normalize_split_arrangement_clip_event(state, event);
    let (candidate_source, description) =
        match crate::lens::workspace::apply_timeline_clip_mutation_to_source(
            &state.source,
            &event,
            &state.lens,
        ) {
            Ok(res) => res,
            Err(message) => return StudioBridgeResponse::Error { message },
        };
    let formatted = crate::formatter::format_script(&candidate_source);
    if let Err(message) = validate_candidate_for_state(state, &formatted) {
        return StudioBridgeResponse::Error { message };
    }
    let single_lane = ffi_studio_events_ext::single_lane_for_domain_event(state, &event);
    apply_authoritative_source_mutation(
        state,
        formatted,
        &description,
        true,
        single_lane.as_deref(),
    );
    record_mutation_and_persist(
        state,
        &description,
        HybridSyncChannelKind::JjTreeAndCasKeyframe,
    );
    snapshot_document_and_studio_response(state)
}

pub(crate) fn ensure_track_mix_strip_mut<'a>(
    metadata: &'a mut StudioProjectMetadata,
    track_id: &str,
) -> &'a mut StudioTrackMixState {
    if let Some(idx) = metadata
        .track_mix_states
        .iter()
        .position(|t| t.track_id == track_id)
    {
        return &mut metadata.track_mix_states[idx];
    }
    metadata.track_mix_states.push(StudioTrackMixState {
        track_id: String::from(track_id),
        track_name: String::from(track_id),
        color_hex: String::from("#5B9BD5"),
        volume_db: 0.0,
        pan: 0.0,
        muted: false,
        soloed: false,
        armed: false,
        send_reverb: 0.15,
        send_delay: 0.10,
        output_bus: String::from("Master"),
        file_path: format!("tracks/{track_id}.tona"),
    });
    let last_idx = metadata.track_mix_states.len().saturating_sub(1);
    &mut metadata.track_mix_states[last_idx]
}

const MIN_TIMELINE_BAR: f64 = 1.0;
const MAX_TIMELINE_BAR: f64 = 256.0;
const MIN_TEMPO_BPM: f64 = 20.0;
const MAX_TEMPO_BPM: f64 = 300.0;

#[derive(Debug, Clone)]
struct NormalizedSetTrackMix {
    track_id: String,
    volume_db: Option<f64>,
    pan: Option<f64>,
    muted: Option<bool>,
    soloed: Option<bool>,
    armed: Option<bool>,
    send_a_db: Option<f64>,
    send_b_db: Option<f64>,
    send_reverb: Option<f64>,
    send_delay: Option<f64>,
    output_bus: Option<String>,
}

fn apply_set_track_mix_plan(
    state: &mut StudioInnerState,
    input: NormalizedSetTrackMix,
) -> (Option<String>, String) {
    let ident = resolve_script_track_ident(&input.track_id, &state.lens);
    let src_vol = state
        .lens
        .mix_rows
        .iter()
        .find(|r| r.target.eq_ignore_ascii_case(&ident))
        .and_then(|r| r.gain_db);
    let strip = ensure_track_mix_strip_mut(&mut state.metadata, &input.track_id);
    if let Some(sv) = src_vol
        && strip.volume_db.abs() < 1.0e-4
        && sv.abs() > 1.0e-4
    {
        strip.volume_db = sv;
    }
    let mut mutation = crate::lens::mix::TrackMixMutation::default();
    let mut has_mix_mutation = false;
    let mut needs_live_sync = false;
    if let Some(v) = input.volume_db.filter(|v| v.is_finite()) {
        let clamped = v.clamp(-60.0, 6.0);
        strip.volume_db = clamped;
        mutation.volume_db = Some(clamped);
        has_mix_mutation = true;
        needs_live_sync = true;
    }
    if let Some(p) = input.pan.filter(|p| p.is_finite()) {
        let clamped = p.clamp(-1.0, 1.0);
        strip.pan = clamped;
        mutation.pan = Some(clamped);
        has_mix_mutation = true;
    }
    if let Some(m) = input.muted {
        strip.muted = m;
        mutation.muted = Some(m);
        has_mix_mutation = true;
        needs_live_sync = true;
    }
    if let Some(s) = input.soloed {
        strip.soloed = s;
        needs_live_sync = true;
    }
    if let Some(a) = input.armed {
        strip.armed = a;
    }
    let parse_legacy_linear_send = |s: f64| {
        let norm = if s < 0.0 {
            ((s + 60.0) / 60.0).clamp(0.0, 1.0)
        } else {
            s.clamp(0.0, 1.0)
        };
        let db = if s < 0.0 {
            s.clamp(-60.0, 6.0)
        } else {
            (norm * 60.0 - 60.0).clamp(-60.0, 6.0)
        };
        (norm, db)
    };
    if let Some(db_raw) = input.send_a_db.filter(|v| v.is_finite()) {
        let db = db_raw.clamp(-60.0, 6.0);
        strip.send_reverb = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        mutation.sends.push((String::from("send_1"), db));
        has_mix_mutation = true;
    } else if let Some(sr) = input.send_reverb.filter(|v| v.is_finite()) {
        let (norm, db) = parse_legacy_linear_send(sr);
        strip.send_reverb = norm;
        mutation.sends.push((String::from("send_1"), db));
        has_mix_mutation = true;
    }
    if let Some(db_raw) = input.send_b_db.filter(|v| v.is_finite()) {
        let db = db_raw.clamp(-60.0, 6.0);
        strip.send_delay = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        mutation.sends.push((String::from("send_2"), db));
        has_mix_mutation = true;
    } else if let Some(sd) = input.send_delay.filter(|v| v.is_finite()) {
        let (norm, db) = parse_legacy_linear_send(sd);
        strip.send_delay = norm;
        mutation.sends.push((String::from("send_2"), db));
        has_mix_mutation = true;
    }
    if let Some(bus) = input.output_bus {
        strip.output_bus = bus;
        if !has_mix_mutation {
            mutation.volume_db = Some(strip.volume_db);
            has_mix_mutation = true;
        }
    }
    let candidate = if has_mix_mutation {
        match crate::lens::mix::materialize_and_update_mix(
            &state.source,
            &ident,
            &mutation,
            &state.lens,
        ) {
            Ok(mutated) => Some(mutated),
            Err(err) => {
                tracing::warn!("Failed to mutate mix block: {err}");
                None
            }
        }
    } else {
        None
    };
    if needs_live_sync {
        crate::ffi::ffi_collab_dispatch::runtime_and_style::sync_live_mixer_solo_and_mute(state);
    }
    (candidate, format!("Mix update on {}", input.track_id))
}

fn plan_project_or_mix_mutation(
    state: &mut StudioInnerState,
    event: StudioDomainEvent,
) -> EventMutationPlan {
    let mut candidate_source: Option<String> = None;
    let mut description = String::from("Studio event");
    let mut sync_channel = HybridSyncChannelKind::LiveWebSocketEphemeral;

    match event {
        StudioDomainEvent::SetTrackMix {
            track_id,
            volume_db,
            pan,
            muted,
            soloed,
            armed,
            send_reverb,
            send_delay,
            output_bus,
        } => {
            let (cand, desc) = apply_set_track_mix_plan(
                state,
                NormalizedSetTrackMix {
                    track_id,
                    volume_db,
                    pan,
                    muted,
                    soloed,
                    armed,
                    send_a_db: None,
                    send_b_db: None,
                    send_reverb,
                    send_delay,
                    output_bus,
                },
            );
            candidate_source = cand;
            description = desc;
        }
        StudioDomainEvent::SetTrackMixDb {
            track_id,
            volume_db,
            pan,
            muted,
            soloed,
            armed,
            send_a_db,
            send_b_db,
            send_reverb,
            send_delay,
            output_bus,
        } => {
            let (cand, desc) = apply_set_track_mix_plan(
                state,
                NormalizedSetTrackMix {
                    track_id,
                    volume_db,
                    pan,
                    muted,
                    soloed,
                    armed,
                    send_a_db,
                    send_b_db,
                    send_reverb,
                    send_delay,
                    output_bus,
                },
            );
            candidate_source = cand;
            description = desc;
        }
        StudioDomainEvent::ToggleTrackMute { track_id, muted } => {
            let ident = resolve_script_track_ident(&track_id, &state.lens);
            let src_vol = state
                .lens
                .mix_rows
                .iter()
                .find(|r| r.target.eq_ignore_ascii_case(&ident))
                .and_then(|r| r.gain_db);
            let strip = ensure_track_mix_strip_mut(&mut state.metadata, &track_id);
            if let Some(sv) = src_vol
                && strip.volume_db.abs() < 1.0e-4
                && sv.abs() > 1.0e-4
            {
                strip.volume_db = sv;
            }
            let new_muted = muted.unwrap_or(!strip.muted);
            strip.muted = new_muted;
            match crate::lens::mix::materialize_and_update_mix(
                &state.source,
                &ident,
                &crate::lens::mix::TrackMixMutation::mute(new_muted),
                &state.lens,
            ) {
                Ok(mutated) => candidate_source = Some(mutated),
                Err(err) => {
                    tracing::debug!(track_id = %track_id, error = %err, "ToggleTrackMute mix materialization skipped");
                }
            }
            crate::ffi::ffi_collab_dispatch::runtime_and_style::sync_live_mixer_solo_and_mute(
                state,
            );
            description = format!("Toggle track mute {track_id}={new_muted}");
        }
        StudioDomainEvent::ToggleTrackSolo { track_id, soloed } => {
            let ident = resolve_script_track_ident(&track_id, &state.lens);
            let src_vol = state
                .lens
                .mix_rows
                .iter()
                .find(|r| r.target.eq_ignore_ascii_case(&ident))
                .and_then(|r| r.gain_db);
            let strip = ensure_track_mix_strip_mut(&mut state.metadata, &track_id);
            if let Some(sv) = src_vol
                && strip.volume_db.abs() < 1.0e-4
                && sv.abs() > 1.0e-4
            {
                strip.volume_db = sv;
            }
            let new_soloed = soloed.unwrap_or(!strip.soloed);
            strip.soloed = new_soloed;
            crate::ffi::ffi_collab_dispatch::runtime_and_style::sync_live_mixer_solo_and_mute(
                state,
            );
            description = format!("Toggle track solo {track_id}={new_soloed}");
        }
        StudioDomainEvent::SetTrackArm { track_id, armed } => {
            let strip = ensure_track_mix_strip_mut(&mut state.metadata, &track_id);
            strip.armed = armed;
            description = format!("Set track arm {track_id}={armed}");
        }
        StudioDomainEvent::StartTakeRecording { timestamp_ms } => {
            take_recording::begin_take(state, timestamp_ms);
            description = format!("Start take recording @ {timestamp_ms}ms");
        }
        StudioDomainEvent::StopTakeRecording { timestamp_ms } => {
            match take_recording::finalize_take(state, timestamp_ms) {
                Ok(src) => {
                    candidate_source = Some(src);
                    description = format!("Stop take recording @ {timestamp_ms}ms");
                }
                Err(e) => description = format!("Stop take recording failed: {e}"),
            }
            sync_channel = HybridSyncChannelKind::JjTreeAndCasKeyframe;
        }
        StudioDomainEvent::UpsertAutomationPoint(p) => {
            let (mutated_src, desc) = ffi_studio_events_ext::compute_upsert_automation_point_source(
                state,
                p,
                normalize_curve_tag,
            );
            candidate_source = Some(mutated_src);
            description = desc;
            sync_channel = HybridSyncChannelKind::JjTreeAndCasKeyframe;
        }
        StudioDomainEvent::UpdateClipAutomationPoint {
            track_id,
            clip_id,
            point_index,
            beat_offset,
            normalized_value,
            curve_to_next,
            tension,
        } => {
            let ident = resolve_script_track_ident(&track_id, &state.lens);
            if !clip_id.is_empty()
                && let Some(clip) = find_clip_mut(
                    &mut state.metadata,
                    &track_id,
                    &clip_id,
                    &state.source,
                    &state.lens,
                )
            {
                let (start_bar, len_bars) = (clip.start_bar, clip.length_bars);
                if let Some(pt) = clip.automation_points.get_mut(point_index) {
                    pt.beat_offset = beat_offset.clamp(0.0, 1.0);
                    pt.normalized_value = normalized_value.clamp(0.0, 1.0);
                    if let Some(c) = curve_to_next {
                        pt.curve_to_next = c;
                    }
                    if let Some(t) = tension {
                        pt.tension = t.clamp(-1.0, 1.0);
                    }
                    let (bar, val, ctag) = (
                        start_bar + pt.beat_offset * len_bars,
                        pt.normalized_value,
                        normalize_curve_tag(&pt.curve_to_next).to_string(),
                    );
                    candidate_source = update_song_automation_lane(
                        &state.source,
                        &state.lens,
                        &format!("{ident}.gain"),
                        bar,
                        format!("{val:.2}"),
                        val,
                        &ctag,
                    );
                    description = format!("Automation edit on {clip_id}");
                    sync_channel = HybridSyncChannelKind::JjTreeAndCasKeyframe;
                }
            } else {
                let bpb = crate::lens::track_stems::extract_meter_beats_per_bar(&state.source);
                let curve_only =
                    beat_offset == 0.0 && normalized_value == 0.0 && curve_to_next.is_some();
                let bar = if curve_only {
                    -1.0
                } else {
                    1.0 + (beat_offset.max(0.0) / bpb)
                };
                let val = normalized_value.clamp(0.0, 1.0);
                let ctag = curve_to_next
                    .as_deref()
                    .map(|c| normalize_curve_tag(c).to_string());
                candidate_source = update_song_automation_lane_at_index(
                    &state.source,
                    &state.lens,
                    &format!("{ident}.gain"),
                    Some(point_index),
                    bar,
                    val,
                    ctag.as_deref(),
                );
                description = format!("Automation edit on {ident}");
                sync_channel = HybridSyncChannelKind::JjTreeAndCasKeyframe;
            }
        }
        StudioDomainEvent::CycleClipAutomationCurve {
            track_id,
            clip_id,
            point_index,
        } => {
            let ident = resolve_script_track_ident(&track_id, &state.lens);
            if let Some(clip) = find_clip_mut(
                &mut state.metadata,
                &track_id,
                &clip_id,
                &state.source,
                &state.lens,
            ) {
                let (start_bar, len_bars) = (clip.start_bar, clip.length_bars);
                if let Some(pt) = clip.automation_points.get_mut(point_index) {
                    let next_curve = match pt.curve_to_next.as_str() {
                        "linear" => ("sCurve", 0.40),
                        "sCurve" => ("exponential", 0.55),
                        "exponential" => ("logarithmic", -0.45),
                        "logarithmic" => ("holdStep", 0.0),
                        _ => ("linear", 0.0),
                    };
                    pt.curve_to_next = String::from(next_curve.0);
                    pt.tension = next_curve.1;
                    let (bar, val, ctag) = (
                        start_bar + pt.beat_offset * len_bars,
                        pt.normalized_value,
                        normalize_curve_tag(&pt.curve_to_next).to_string(),
                    );
                    candidate_source = update_song_automation_lane(
                        &state.source,
                        &state.lens,
                        &format!("{ident}.gain"),
                        bar,
                        format!("{val:.2}"),
                        val,
                        &ctag,
                    );
                    description = format!("Cycle automation curve on {clip_id}");
                    sync_channel = HybridSyncChannelKind::JjTreeAndCasKeyframe;
                }
            }
        }
        StudioDomainEvent::UpsertTempoNode {
            bar,
            bpm,
            curve_to_next,
            time_signature,
        } => {
            let (clamped_bar, clamped_bpm) = (
                bar.clamp(MIN_TIMELINE_BAR, MAX_TIMELINE_BAR),
                bpm.clamp(MIN_TEMPO_BPM, MAX_TEMPO_BPM),
            );
            if let Some(existing) = state.metadata.master_tempo_map.iter_mut().find(|n| {
                (n.bar - clamped_bar).abs() < ffi_studio_events_ext::TEMPO_NODE_BAR_TOLERANCE
            }) {
                existing.bpm = clamped_bpm;
                existing.curve_to_next.clone_from(&curve_to_next);
                existing.time_signature.clone_from(&time_signature);
            } else {
                state.metadata.master_tempo_map.push(StudioTempoNodeState {
                    bar: clamped_bar,
                    bpm: clamped_bpm,
                    curve_to_next: curve_to_next.clone(),
                    time_signature,
                });
                state.metadata.master_tempo_map.sort_by(|a, b| {
                    a.bar
                        .partial_cmp(&b.bar)
                        .unwrap_or(core::cmp::Ordering::Equal)
                });
            }
            candidate_source = ffi_studio_events_ext::lower_tempo_node_to_source(
                &state.source,
                &state.lens,
                (clamped_bar, clamped_bpm),
                normalize_curve_tag(&curve_to_next),
            );
            description = format!("Tempo node {clamped_bpm:.1} BPM at bar {clamped_bar:.2}");
            sync_channel = HybridSyncChannelKind::JjTreeAndCasKeyframe;
        }
        StudioDomainEvent::AddCommentPin {
            pin_id,
            track_id,
            bar_position,
            author_name,
            author_color_hex,
            summary,
        } => {
            let clamped_bar = bar_position.clamp(MIN_TIMELINE_BAR, MAX_TIMELINE_BAR);
            state.metadata.comment_pins.push(StudioCommentPinState {
                pin_id: pin_id.clone(),
                track_id,
                bar_position: clamped_bar,
                end_bar: (clamped_bar + 1.0).clamp(MIN_TIMELINE_BAR, MAX_TIMELINE_BAR),
                author_name,
                author_color_hex,
                summary,
                resolved: false,
                replies: Vec::new(),
            });
            description = format!("Add comment pin {pin_id}");
            sync_channel = HybridSyncChannelKind::JjTreeAndCasKeyframe;
        }
        StudioDomainEvent::ReplyCommentPin {
            pin_id,
            author_name,
            author_color_hex,
            body,
            is_agent,
            proposed_code,
        } => {
            if let Some(pin) = state
                .metadata
                .comment_pins
                .iter_mut()
                .find(|p| p.pin_id == pin_id)
            {
                pin.replies.push(StudioCommentReplyState {
                    author_name,
                    author_color_hex,
                    body,
                    is_agent,
                    proposed_code,
                });
                description = format!("Reply to comment pin {pin_id}");
                sync_channel = HybridSyncChannelKind::JjTreeAndCasKeyframe;
            }
        }
        StudioDomainEvent::SetCommentPinResolved { pin_id, resolved } => {
            if let Some(pin) = state
                .metadata
                .comment_pins
                .iter_mut()
                .find(|p| p.pin_id == pin_id)
            {
                pin.resolved = resolved;
                description = format!("Set comment pin {pin_id} resolved={resolved}");
                sync_channel = HybridSyncChannelKind::JjTreeAndCasKeyframe;
            }
        }
        _ => {
            let (cand, desc, chan) =
                ffi_studio_events_ext::plan_workspace_or_system_mutation(state, event);
            return EventMutationPlan {
                candidate_source: cand,
                description: desc,
                sync_channel: chan,
            };
        }
    }

    EventMutationPlan {
        candidate_source,
        description,
        sync_channel,
    }
}

/// Writes `wav_bytes` to both the CAS path and the human-readable alias under `storage_dir`.
///
/// # Errors
/// Returns the first I/O error from creating a parent directory or writing either file.
pub(crate) fn write_wav_to_cas_and_alias(
    storage_dir: &std::path::Path,
    cas_rel: &str,
    alias_rel: &str,
    wav_bytes: &[u8],
) -> std::io::Result<()> {
    for rel in [cas_rel, alias_rel] {
        let full = storage_dir.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&full, wav_bytes)?;
    }
    Ok(())
}

use crate::ffi::ffi_collab_dispatch::handle_bounce_in_place;
pub(crate) use crate::ffi::ffi_collab_dispatch::{
    handle_apply_surgical_edit, handle_preview_style_mutation, handle_resolve_musical_conflict,
};

fn handle_dispatch_studio_event_inner(
    state: &mut StudioInnerState,
    event: StudioDomainEvent,
) -> StudioBridgeResponse {
    if matches!(event, StudioDomainEvent::ConsolidateSelection { .. })
        && let Some(resp) =
            ffi_studio_events_ext::handle_mixer_and_ergonomics_event(state, event.clone())
    {
        return resp;
    }
    if let Some(resp) = ffi_studio_events_ext::handle_extended_studio_event(state, event.clone()) {
        return resp;
    }
    if let Some(resp) = jj_dispatch::try_handle_jj_or_collab_event(state, &event) {
        return resp;
    }
    match event {
        StudioDomainEvent::BounceInPlace {
            track_id,
            start_beat,
            duration_beats,
        } => return handle_bounce_in_place(state, track_id, start_beat, duration_beats),
        StudioDomainEvent::ResolveMusicalConflict {
            conflict_id,
            file_path,
            track_id,
            kept_side,
            chosen_side_index,
            expression,
        } => {
            return handle_resolve_musical_conflict(
                state,
                conflict_id,
                file_path,
                track_id,
                kept_side,
                chosen_side_index,
                expression,
            );
        }
        StudioDomainEvent::PreviewStyleMutation {
            track_id,
            track_file: _,
            humanize,
            harmonic_tension,
            strum_ms,
            euclidean_density,
            syncopation,
        } => {
            return handle_preview_style_mutation(
                state,
                track_id,
                humanize,
                harmonic_tension,
                strum_ms,
                euclidean_density,
                syncopation,
            );
        }
        StudioDomainEvent::ApplySurgicalEdit {
            start_byte,
            end_byte,
            replacement_text,
            relative_path,
        } => {
            return handle_apply_surgical_edit(
                state,
                start_byte,
                end_byte,
                replacement_text,
                relative_path,
            );
        }
        StudioDomainEvent::PlayTestTone {
            active,
            frequency_hz,
            level_db,
            driver,
            output_device,
        } => {
            return crate::ffi_extended_commands::handle_play_test_tone(
                state,
                active,
                frequency_hz,
                level_db,
                driver,
                output_device,
            );
        }
        StudioDomainEvent::GetMusicalConflicts | StudioDomainEvent::UnrecognizedEvent => {
            return snapshot_document_and_studio_response(state);
        }
        StudioDomainEvent::SetScale { root, scale } => {
            let updated = crate::lens::update_scale_in_source(&state.source, &root, &scale);
            return crate::ffi_studio_state::apply_new_source_and_persist(
                state,
                updated,
                true,
                &format!("Set scale {root} {scale}"),
            );
        }
        StudioDomainEvent::SetLoopRegion {
            start_beats,
            end_beats,
            enabled,
        } => {
            const DEFAULT_LOOP_ENABLED: bool = true;
            let is_enabled = enabled.unwrap_or(DEFAULT_LOOP_ENABLED) && end_beats > start_beats;
            if let Some(ref mut g) = state.runtime.current_graph {
                g.loop_region_beats =
                    (end_beats > start_beats).then_some((start_beats.max(0.0), end_beats));
                g.loop_enabled = is_enabled;
            }
            if let Some(updated) = crate::lens::workspace::update_song_loop_region_in_source(
                &state.source,
                &state.lens,
                start_beats,
                end_beats,
                is_enabled,
            ) {
                return crate::ffi_studio_state::apply_new_source_and_persist(
                    state,
                    updated,
                    true,
                    &format!("Set loop region {start_beats}..{end_beats} (enabled={is_enabled})"),
                );
            }
            return snapshot_document_and_studio_response(state);
        }
        StudioDomainEvent::ApplyWorkspaceFileEdit {
            relative_path,
            content,
            start_byte,
            end_byte,
            replacement_text,
        } => {
            let edit_res = if let (Some(s), Some(e), Some(rep)) =
                (start_byte, end_byte, replacement_text.as_deref())
            {
                crate::lens::apply_workspace_byte_range_edit_to_source(
                    &state.source,
                    &relative_path,
                    s,
                    e,
                    rep,
                )
            } else {
                let text = content.as_deref().unwrap_or("");
                crate::lens::apply_workspace_file_edit_to_source(
                    &state.source,
                    &relative_path,
                    text,
                )
            };
            if state.workspace_files.is_empty() {
                state.workspace_files = crate::lens::workspace_files_from_source(&state.source);
            }
            let (joined, _ws_files, _changed) = match edit_res {
                Ok(res) => res,
                Err(message) => return StudioBridgeResponse::Error { message },
            };
            let stem_key = relative_path
                .trim()
                .trim_start_matches("tracks/")
                .trim_end_matches(".tona")
                .to_string();
            if !stem_key.is_empty() && stem_key != "main" {
                let lane_src = content.unwrap_or_else(|| {
                    crate::lens::extract_lane_source_from_main(&relative_path, &joined)
                });
                state.workspace.track_sources.insert(stem_key, lane_src);
            }
            state.active_track_file.clone_from(&relative_path);
            return crate::ffi_studio_state::apply_new_source_and_persist(
                state,
                joined,
                true,
                &format!("Apply workspace file edit {relative_path}"),
            );
        }
        StudioDomainEvent::SetSidechainSource {
            target_track,
            source_track,
            target_device,
        } => {
            return device_preset_and_bypass::handle_set_sidechain_source_event(
                state,
                &target_track,
                &source_track,
                target_device.as_deref(),
            );
        }
        StudioDomainEvent::ApplyDevicePreset(payload) => {
            return device_preset_and_bypass::handle_apply_device_preset_event(state, &payload);
        }
        StudioDomainEvent::ToggleDeviceBypass(payload) => {
            return device_preset_and_bypass::handle_toggle_device_bypass_event(state, &payload);
        }
        StudioDomainEvent::ResetProjectToStarter => return handle_reset_project_to_starter(state),
        StudioDomainEvent::SplitArrangementClip { .. }
        | StudioDomainEvent::TrimArrangementClip { .. }
        | StudioDomainEvent::MoveArrangementClip { .. }
        | StudioDomainEvent::PasteArrangementClip(_)
        | StudioDomainEvent::SetClipColor(_)
        | StudioDomainEvent::RenameArrangementClip(_)
        | StudioDomainEvent::SlipArrangementClip { .. }
        | StudioDomainEvent::UpdateClipFade { .. }
        | StudioDomainEvent::UpdateClipGainAndTension { .. }
        | StudioDomainEvent::SetClipMuted { .. }
        | StudioDomainEvent::DuplicateArrangementClip { .. } => {
            return handle_timeline_clip_event(state, event);
        }
        _ => {}
    }

    let prev_metadata = state.metadata.clone();
    let single_lane = ffi_studio_events_ext::single_lane_for_domain_event(state, &event);
    let plan = plan_project_or_mix_mutation(state, event);

    if let Some(candidate_source) = plan.candidate_source {
        let formatted = crate::formatter::format_script(&candidate_source);
        if let Err(message) = validate_candidate_for_state(state, &formatted) {
            state.metadata = prev_metadata;
            return StudioBridgeResponse::Error { message };
        }
        apply_authoritative_source_mutation(
            state,
            formatted,
            &plan.description,
            false,
            single_lane.as_deref(),
        );
    } else {
        state.revision += 1;
    }

    record_mutation_and_persist(state, &plan.description, plan.sync_channel);
    snapshot_document_and_studio_response(state)
}

/// Result of applying a studio domain event to the studio state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyStudioEventResult {
    pub success: bool,
    pub updated_source: String,
    pub source: String,
    pub description: String,
    pub response: StudioBridgeResponse,
}

impl ApplyStudioEventResult {
    #[must_use]
    pub fn new(source: String, description: String, response: StudioBridgeResponse) -> Self {
        let success = !matches!(response, StudioBridgeResponse::Error { .. });
        Self {
            success,
            updated_source: source.clone(),
            source,
            description,
            response,
        }
    }

    #[must_use]
    pub fn updated_script(&self) -> &str {
        &self.updated_source
    }
}

/// Applies a studio domain event directly to the studio inner state,
/// executing AST mutations or mixer updates and returning [`ApplyStudioEventResult`].
pub(crate) fn apply_studio_event(
    state: &mut StudioInnerState,
    event: StudioDomainEvent,
) -> ApplyStudioEventResult {
    let desc = match &event {
        StudioDomainEvent::BounceInPlace { track_id, .. } => format!("Bounce in place {track_id}"),
        StudioDomainEvent::StartTakeRecording { timestamp_ms } => {
            format!("Start take recording @ {timestamp_ms}ms")
        }
        StudioDomainEvent::StopTakeRecording { timestamp_ms } => {
            format!("Stop take recording @ {timestamp_ms}ms")
        }
        StudioDomainEvent::SetTrackArm { track_id, armed } => {
            format!("Set track arm {track_id}={armed}")
        }
        _ => String::from("Studio domain event"),
    };
    let response = handle_dispatch_studio_event_inner(state, event);
    ApplyStudioEventResult::new(state.source.clone(), desc, response)
}

pub(crate) fn handle_dispatch_studio_event(
    state: &mut StudioInnerState,
    event: StudioDomainEvent,
) -> StudioBridgeResponse {
    apply_studio_event(state, event).response
}
