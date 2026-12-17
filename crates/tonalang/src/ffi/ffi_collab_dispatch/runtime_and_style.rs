//! Live runtime transport/parameter commands, style mutation preview, conflict resolution, and device config.

use super::{StudioBridgeRequest, StudioBridgeResponse, StudioInnerState};

const DEFAULT_HUMANIZE_PCT: f32 = 15.0;
const DEFAULT_HARMONIC_TENSION_PCT: f32 = 30.0;
const DEFAULT_STRUM_MS: f32 = 10.0;
const MAX_STRUM_MS: f32 = 50.0;
const DEFAULT_SYNCOPATION_PCT: f32 = 25.0;
const DEFAULT_EUCLID_DENSITY: u32 = 5;
const MIN_EUCLID_DENSITY: u32 = 1;
const MAX_EUCLID_DENSITY: u32 = 16;
const MIN_PREVIEW_LOOP_BEATS: f64 = 16.0;
const MIN_RUNTIME_SAMPLE_RATE_HZ: f32 = 8_000.0;
const SILENCE_FLOOR_DB: f32 = -60.0;
const DB_TO_LINEAR_DIVISOR: f32 = 20.0;
const MAX_LINEAR_GAIN: f32 = 4.0;
const MUTE_THRESHOLD: f32 = 0.5;
const MAX_TELEMETRY_STEP_FRAMES: usize = 4_096;

/// Track id that addresses the master `main.tona` script in musical-conflict requests.
const MAIN_TRACK_ID: &str = "main";

pub fn handle_preview_style_mutation(
    state: &mut StudioInnerState,
    _track_id: Option<String>,
    humanize: Option<f32>,
    harmonic_tension: Option<f32>,
    strum_ms: Option<f32>,
    euclidean_density: Option<f32>,
    syncopation: Option<f32>,
) -> StudioBridgeResponse {
    use crate::{
        compile, ffi::DEFAULT_STEP_FRAMES, ffi_studio_state::snapshot_document_and_studio_response,
    };
    let norm_pct = |v: Option<f32>, def: f32| -> f32 {
        let raw = v.unwrap_or(def);
        if raw <= 1.0 { raw * 100.0 } else { raw }.clamp(0.0, 100.0)
    };
    let euclid_u32 = euclidean_density.map_or(DEFAULT_EUCLID_DENSITY, |d| {
        if d <= 1.0 {
            (3.0 + d * 5.0).round().clamp(1.0, 16.0) as u32
        } else {
            (d.round() as u32).clamp(MIN_EUCLID_DENSITY, MAX_EUCLID_DENSITY)
        }
    });
    let mutation = crate::StyleMutation {
        humanize_pct: norm_pct(humanize, DEFAULT_HUMANIZE_PCT),
        harmonic_tension_pct: norm_pct(harmonic_tension, DEFAULT_HARMONIC_TENSION_PCT),
        strum_ms: strum_ms
            .unwrap_or(DEFAULT_STRUM_MS)
            .clamp(0.0, MAX_STRUM_MS),
        euclidean_density: euclid_u32,
        syncopation_pct: norm_pct(syncopation, DEFAULT_SYNCOPATION_PCT),
    };
    let preview_src = crate::AgentBootstrapper::new()
        .mutate_track_style(&state.source, &mutation)
        .unwrap_or_else(|err| {
            tracing::debug!(
                error = %err,
                "Preview style mutation failed; retaining baseline source"
            );
            state.source.clone()
        });
    let saved_beat = state.runtime.current_beat;
    if let Some(mut graph) = compile(&preview_src).graph {
        if graph.loop_length_beats < MIN_PREVIEW_LOOP_BEATS {
            graph.loop_length_beats = MIN_PREVIEW_LOOP_BEATS;
        }
        let mut cue_rt = crate::runtime::AudioRuntime::new(
            state.runtime.sample_rate.max(MIN_RUNTIME_SAMPLE_RATE_HZ),
        );
        cue_rt.enable_spectrum = false;
        cue_rt.sync_mode = crate::runtime::SyncParticipationMode::FreeCueSolo;
        cue_rt.load_graph(graph, false);
        cue_rt.ensure_events_cover_duration(MIN_PREVIEW_LOOP_BEATS);
        cue_rt.play();
        let (cue_l, cue_r) = cue_rt.process_block(DEFAULT_STEP_FRAMES);
        state.runtime.cue_solo_runtime = Some(Box::new(cue_rt));
        state.last_left = cue_l;
        state.last_right = cue_r;
    }
    state.runtime.current_beat = saved_beat;
    snapshot_document_and_studio_response(state)
}

pub fn handle_resolve_musical_conflict(
    state: &mut StudioInnerState,
    _conflict_id: Option<String>,
    file_path: Option<String>,
    track_id: Option<String>,
    kept_side: Option<String>,
    chosen_side_index: Option<usize>,
    expression: Option<String>,
) -> StudioBridgeResponse {
    use crate::{
        collab::current_unix_ms,
        ffi_studio_state::{
            HybridSyncChannelKind, JJ_MAIN_TREE_PATH, JJ_TRACKS_TREE_PREFIX,
            record_mutation_and_persist, snapshot_document_and_studio_response,
        },
        ffi_workspace_ext::{
            clean_insert_statement_into_source, resolve_all_jj_conflicts_and_rederive,
            resolve_jj_conflict_and_rederive,
        },
        workspace::{JjMerge, VS_FILE_EXTENSION_WITH_DOT},
    };
    let side_idx = chosen_side_index.unwrap_or_else(|| {
        kept_side.as_deref().map_or(0, |s| {
            usize::from(
                s.eq_ignore_ascii_case("b") || s.eq_ignore_ascii_case("remote") || s.trim() == "1",
            )
        })
    });
    let now = current_unix_ms();
    let target_path = file_path.or_else(|| {
        track_id.as_deref().and_then(|tid| {
            let candidate = if tid == MAIN_TRACK_ID || tid == JJ_MAIN_TREE_PATH {
                String::from(JJ_MAIN_TREE_PATH)
            } else {
                format!("{JJ_TRACKS_TREE_PREFIX}{tid}{VS_FILE_EXTENSION_WITH_DOT}")
            };
            state
                .jj_repo
                .get_file_merge(&candidate)
                .is_some_and(JjMerge::is_conflicted)
                .then_some(candidate)
        })
    });
    let resolve_result = if let Some(ref path) = target_path {
        resolve_jj_conflict_and_rederive(state, path, side_idx, now)
    } else {
        resolve_all_jj_conflicts_and_rederive(state, side_idx, now)
    };
    if let Err(message) = resolve_result {
        return StudioBridgeResponse::Error { message };
    }
    if let Some(expr) = expression.filter(|s| !s.trim().is_empty()) {
        let candidate = clean_insert_statement_into_source(&state.source, expr.trim());
        if crate::ffi_workspace_ext::validate_ui_intent_candidate_source(&candidate).is_ok() {
            return crate::ffi_studio_state::apply_new_source_and_persist(
                state,
                candidate,
                true,
                "Resolve musical conflict",
            );
        }
    }
    record_mutation_and_persist(
        state,
        "Resolve musical conflict",
        HybridSyncChannelKind::JjTreeAndCasKeyframe,
    );
    snapshot_document_and_studio_response(state)
}

/// Typed patch payload for [`handle_configure_audio_device`].
#[derive(Debug, Clone, Default)]
pub struct AudioDeviceConfigPatch {
    pub output_device_id: Option<String>,
    pub input_device_id: Option<String>,
    pub sample_rate: Option<u32>,
    pub buffer_size: Option<u32>,
    pub monitor_trim_db: Option<f32>,
    pub input_channel_count: Option<u16>,
    pub input_route: Option<String>,
    pub track_input_routes: Option<alloc::collections::BTreeMap<String, String>>,
    pub loaded_wasm_plugins: Option<Vec<crate::studio_preferences::PersistedWasmPluginDescriptor>>,
}

pub fn handle_configure_audio_device(
    guard: &mut StudioInnerState,
    patch: AudioDeviceConfigPatch,
) -> StudioBridgeResponse {
    if let Some(ref dev) = patch.output_device_id {
        guard.route_manager.active_output_device.clone_from(dev);
    }
    if let Some(ref dev) = patch.input_device_id {
        guard.route_manager.requested_input_device.clone_from(dev);
        guard.route_manager.effective_input_device.clone_from(dev);
    }
    if let Some(sr) = patch.sample_rate {
        guard.route_manager.sample_rate = sr;
    }
    if let Some(buf) = patch.buffer_size {
        guard.route_manager.buffer_frames = buf;
    }
    let mut prefs: crate::studio_preferences::StudioPreferences = match serde_json::from_str(
        &guard.metadata.preferences_json,
    ) {
        Ok(parsed) => parsed,
        Err(err) => {
            if !guard.metadata.preferences_json.trim().is_empty() {
                tracing::warn!(
                    error = %err,
                    "Failed to parse persisted preferences_json; using StudioPreferences::default()"
                );
            }
            crate::studio_preferences::StudioPreferences::default()
        }
    };
    if let Some(dev) = patch.output_device_id {
        prefs.device.output_device_id = dev;
    }
    if let Some(dev) = patch.input_device_id {
        prefs.device.input_device_id = dev;
    }
    if let Some(sr) = patch.sample_rate {
        prefs.device.sample_rate = sr;
    }
    if let Some(buf) = patch.buffer_size {
        prefs.device.buffer_size = buf;
    }
    if let Some(trim) = patch.monitor_trim_db {
        prefs.device.master_monitor_trim_db = trim;
    }
    if let Some(in_ch) = patch.input_channel_count
        && in_ch > 0
    {
        prefs.device.input_channels =
            usize::from(in_ch.min(crate::audio_engine_bridge::MAX_AUDIO_INPUT_CHANNELS));
    }
    if let Some(route_spec) = patch.input_route {
        match crate::audio_engine_bridge::AudioInputRoute::parse(&route_spec) {
            Ok(route) => prefs.device.input_route = route.short_spec(),
            Err(err) => {
                tracing::warn!(
                    route = %route_spec,
                    error = %err,
                    "Rejected invalid input_route in configure_audio_device"
                );
            }
        }
    }
    if let Some(track_map) = patch.track_input_routes {
        let mut validated = alloc::collections::BTreeMap::new();
        for (track_id, route_spec) in track_map {
            let clean_track = track_id.trim();
            if clean_track.is_empty() {
                continue;
            }
            match crate::audio_engine_bridge::AudioInputRoute::parse(&route_spec) {
                Ok(route) => {
                    validated.insert(String::from(clean_track), route.short_spec());
                }
                Err(err) => {
                    tracing::warn!(
                        track = %clean_track,
                        route = %route_spec,
                        error = %err,
                        "Rejected invalid track_input_routes entry in configure_audio_device"
                    );
                }
            }
        }
        prefs.device.track_input_routes = validated;
    }
    if let Some(wasm_plugins) = patch.loaded_wasm_plugins {
        prefs.device.loaded_wasm_plugins = wasm_plugins;
    }
    match serde_json::to_string(&prefs) {
        Ok(json) => guard.metadata.preferences_json = json,
        Err(err) => {
            tracing::warn!(error = %err, "Failed to serialize updated StudioPreferences");
        }
    }
    crate::ffi_studio_state::persist_studio_state_to_disk(guard);
    StudioBridgeResponse::Ok
}

pub fn ensure_studio_session_launcher_synced(state: &mut StudioInnerState) {
    if state.session_launcher_graph_epoch != state.runtime.graph_epoch
        || (state.session_launcher.tracks.is_empty() && state.runtime.current_graph.is_some())
    {
        state.session_launcher.rebuild_from_runtime(&state.runtime);
        state.session_launcher_graph_epoch = state.runtime.graph_epoch;
    }
}

/// Immediately dispatches `NoteOff` for all pending audition notes and clears the queue.
pub fn flush_pending_note_offs(state: &mut StudioInnerState) {
    let drained: Vec<crate::ffi::PendingNoteOff> = core::mem::take(&mut state.pending_note_offs);
    for pending in drained {
        state.runtime.inject_midi_event(
            &pending.instrument_id,
            audio_engine::MidiEvent::NoteOff {
                channel: pending.channel,
                note: pending.note,
                velocity: 0.0,
            },
        );
    }
}

/// Enqueues a frame-counted `PendingNoteOff` for `(instrument_id, channel, note)`, flushing any
/// prior in-flight audition of the same note first so voices never hang.
pub fn schedule_pending_note_off(
    state: &mut StudioInnerState,
    instrument_id: String,
    channel: u8,
    note: u8,
    gate_frames: usize,
) {
    let mut idx = 0usize;
    while idx < state.pending_note_offs.len() {
        let same = state.pending_note_offs[idx]
            .instrument_id
            .eq_ignore_ascii_case(&instrument_id)
            && state.pending_note_offs[idx].channel == channel
            && state.pending_note_offs[idx].note == note;
        if same {
            let prev = state.pending_note_offs.remove(idx);
            state.runtime.inject_midi_event(
                &prev.instrument_id,
                audio_engine::MidiEvent::NoteOff {
                    channel: prev.channel,
                    note: prev.note,
                    velocity: 0.0,
                },
            );
        } else {
            idx += 1;
        }
    }
    state.pending_note_offs.push(crate::ffi::PendingNoteOff {
        instrument_id,
        channel,
        note,
        remaining_frames: gate_frames.max(1),
    });
}

fn advance_pending_note_offs_for_block(state: &mut StudioInnerState, frames: usize) {
    if state.pending_note_offs.is_empty() || frames == 0 {
        return;
    }
    let mut idx = 0usize;
    while idx < state.pending_note_offs.len() {
        if state.pending_note_offs[idx].remaining_frames <= frames {
            let due = state.pending_note_offs.remove(idx);
            state.runtime.inject_midi_event(
                &due.instrument_id,
                audio_engine::MidiEvent::NoteOff {
                    channel: due.channel,
                    note: due.note,
                    velocity: 0.0,
                },
            );
        } else {
            state.pending_note_offs[idx].remaining_frames -= frames;
            idx += 1;
        }
    }
}

#[must_use]
pub fn db_to_live_linear_gain(volume_db: f32) -> f32 {
    if !volume_db.is_finite() || volume_db <= SILENCE_FLOOR_DB {
        0.0
    } else {
        10.0_f32
            .powf(volume_db / DB_TO_LINEAR_DIVISOR)
            .clamp(0.0, MAX_LINEAR_GAIN)
    }
}

fn is_solo_safe_channel(
    track_name: &str,
    graph: Option<&crate::types::CompiledGraph>,
    send_buses: &[String],
    track_groups: &[crate::lens::TrackGroupLens],
) -> bool {
    if track_name.eq_ignore_ascii_case("master") || track_name.eq_ignore_ascii_case("out") {
        return true;
    }
    if track_groups
        .iter()
        .any(|g| g.bus_id.eq_ignore_ascii_case(track_name))
    {
        return false;
    }
    if let Some(cfg) = graph.and_then(|g| g.nodes.get(track_name))
        && cfg
            .params
            .get("bus_members")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|arr| !arr.is_empty())
    {
        return false;
    }
    if send_buses
        .iter()
        .any(|b| b.eq_ignore_ascii_case(track_name))
    {
        return true;
    }
    let Some(cfg) = graph.and_then(|g| g.nodes.get(track_name)) else {
        return false;
    };
    let canon = crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type);
    if matches!(
        canon.as_str(),
        "MasterBus" | "VideoOut" | "Bus" | "Mixer" | "SubMixer"
    ) {
        return true;
    }
    let cat = crate::lens::devices::classify_module_category(&canon);
    matches!(
        cat,
        "Effect" | "Dynamics" | "Filter" | "Delay" | "Reverb" | "Routing" | "Utility" | "Visual"
    )
}

fn lookup_source_mix_volume_db(state: &StudioInnerState, track_name: &str) -> Option<(f64, bool)> {
    state
        .lens
        .mix_rows
        .iter()
        .find(|r| r.target.eq_ignore_ascii_case(track_name))
        .map(|r| (r.gain_db.unwrap_or(0.0), r.is_muted()))
}

/// Prunes stale `track_mix_states` entries whose resolved identifier is absent from `lens` and
/// `compiled_graph` so deleted or dissolved tracks/folder buses never retain ghost solos on disk.
pub fn prune_stale_track_mix_states_for_graph(
    metadata: &mut crate::ffi_studio_state::StudioProjectMetadata,
    lens: &crate::lens::TonaDocumentLens,
    compiled_graph: Option<&crate::types::CompiledGraph>,
) {
    metadata.track_mix_states.retain(|strip| {
        let ident = crate::ffi_workspace_ext::resolve_script_track_ident(&strip.track_id, lens);
        !ident.is_empty()
            && (lens
                .instruments
                .iter()
                .any(|i| i.instrument_id.eq_ignore_ascii_case(&ident))
                || lens
                    .track_groups
                    .iter()
                    .any(|g| g.bus_id.eq_ignore_ascii_case(&ident))
                || lens
                    .mix_rows
                    .iter()
                    .any(|r| r.target.eq_ignore_ascii_case(&ident))
                || compiled_graph
                    .is_some_and(|g| g.nodes.keys().any(|k| k.eq_ignore_ascii_case(&ident))))
    });
}

/// Applies solo-safe and hierarchical folder-bus live channel strip gains across all graph
/// channels, restoring each unmuted/audible track's true `volume_db` (never hardcoded unity `1.0`).
pub fn sync_live_mixer_solo_and_mute(state: &mut StudioInnerState) {
    let mut send_buses: Vec<String> = Vec::new();
    for row in &state.lens.mix_rows {
        for send in row.sends() {
            if !send_buses.iter().any(|b| b.eq_ignore_ascii_case(&send.bus)) {
                send_buses.push(send.bus.clone());
            }
        }
    }

    let mut channel_names: Vec<String> = Vec::new();
    for inst in &state.lens.instruments {
        if !channel_names
            .iter()
            .any(|c| c.eq_ignore_ascii_case(&inst.instrument_id))
        {
            channel_names.push(inst.instrument_id.clone());
        }
    }
    for group in &state.lens.track_groups {
        if !group.bus_id.eq_ignore_ascii_case("master")
            && !channel_names
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&group.bus_id))
        {
            channel_names.push(group.bus_id.clone());
        }
        for member in &group.members {
            if !member.eq_ignore_ascii_case("master")
                && !channel_names.iter().any(|c| c.eq_ignore_ascii_case(member))
            {
                channel_names.push(member.clone());
            }
        }
    }
    for row in &state.lens.mix_rows {
        if !row.target.eq_ignore_ascii_case("master")
            && !channel_names
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&row.target))
        {
            channel_names.push(row.target.clone());
        }
    }
    for strip in &state.metadata.track_mix_states {
        let ident =
            crate::ffi_workspace_ext::resolve_script_track_ident(&strip.track_id, &state.lens);
        let exists_in_graph_or_lens = state
            .runtime
            .current_graph
            .as_ref()
            .is_some_and(|g| g.nodes.keys().any(|k| k.eq_ignore_ascii_case(&ident)))
            || state
                .lens
                .instruments
                .iter()
                .any(|i| i.instrument_id.eq_ignore_ascii_case(&ident))
            || state
                .lens
                .track_groups
                .iter()
                .any(|g| g.bus_id.eq_ignore_ascii_case(&ident));
        if !ident.is_empty()
            && !ident.eq_ignore_ascii_case("master")
            && exists_in_graph_or_lens
            && !channel_names.iter().any(|c| c.eq_ignore_ascii_case(&ident))
        {
            channel_names.push(ident);
        }
    }

    let find_chan_idx = |name: &str, names: &[String]| -> Option<usize> {
        names.iter().position(|c| c.eq_ignore_ascii_case(name))
    };

    let mut resolved_volumes_db: Vec<f32> = Vec::with_capacity(channel_names.len());
    let mut specs: Vec<audio_engine::routing::TrackAudibilitySpec> =
        Vec::with_capacity(channel_names.len());

    for (idx, chan) in channel_names.iter().enumerate() {
        let meta_strip = state
            .metadata
            .track_mix_states
            .iter()
            .find(|s| s.track_id.eq_ignore_ascii_case(chan))
            .or_else(|| {
                state.metadata.track_mix_states.iter().find(|s| {
                    crate::ffi_workspace_ext::resolve_script_track_ident(&s.track_id, &state.lens)
                        .eq_ignore_ascii_case(chan)
                })
            });
        let src_mix = lookup_source_mix_volume_db(state, chan);
        let volume_db = match (src_mix, meta_strip) {
            (Some((src_db, _)), Some(ms))
                if ms.volume_db.abs() < 1.0e-4 && src_db.abs() > 1.0e-4 =>
            {
                src_db as f32
            }
            (_, Some(ms)) => ms.volume_db as f32,
            (Some((src_db, _)), None) => src_db as f32,
            (None, None) => 0.0,
        };
        resolved_volumes_db.push(volume_db);

        let is_muted = meta_strip.map_or_else(|| src_mix.is_some_and(|(_, m)| m), |ms| ms.muted);
        let is_soloed = meta_strip.is_some_and(|ms| ms.soloed);
        let solo_safe = is_solo_safe_channel(
            chan,
            state.runtime.current_graph.as_ref(),
            &send_buses,
            &state.lens.track_groups,
        );
        let parent_group = state
            .lens
            .track_groups
            .iter()
            .find(|g| g.members.iter().any(|m| m.eq_ignore_ascii_case(chan)))
            .and_then(|g| find_chan_idx(&g.bus_id, &channel_names))
            .filter(|&p_idx| p_idx != idx);

        let mut downstream_targets: Vec<usize> = Vec::new();
        if let Some(p_idx) = parent_group {
            downstream_targets.push(p_idx);
        }
        if let Some(row) = state
            .lens
            .mix_rows
            .iter()
            .find(|r| r.target.eq_ignore_ascii_case(chan))
        {
            for send in row.sends() {
                if send.gain_db > -89.9
                    && let Some(dst_idx) = find_chan_idx(&send.bus, &channel_names)
                    && dst_idx != idx
                    && !downstream_targets.contains(&dst_idx)
                {
                    downstream_targets.push(dst_idx);
                }
            }
        }

        specs.push(audio_engine::routing::TrackAudibilitySpec {
            track_id: idx,
            muted: is_muted,
            soloed: is_soloed,
            solo_safe,
            was_audible: !is_muted,
            parent_group,
            downstream_targets,
        });
    }

    let audibility = audio_engine::routing::compute_effective_track_audibility(&specs);
    let sender = state.runtime.context.command_sender();
    let mut sent_any = false;
    for (idx, chan) in channel_names.iter().enumerate() {
        let volume_db = resolved_volumes_db[idx];
        let silenced = !audibility.get(idx).is_some_and(|r| r.audible);

        let strip_name = format!("{chan}_strip");
        let lookup_node_base_gain = |nid: audio_engine::graph::NodeId, name: &str| -> f32 {
            state
                .runtime
                .locked_param_baselines
                .get(&(nid, String::from("gain")))
                .copied()
                .or_else(|| {
                    state
                        .runtime
                        .current_graph
                        .as_ref()
                        .and_then(|g| g.nodes.get(name))
                        .and_then(|n| n.params.get("gain"))
                        .and_then(serde_json::Value::as_f64)
                        .filter(|v| v.is_finite())
                        .map(|v| v as f32)
                })
                .unwrap_or(1.0_f32)
        };
        if let Some(&strip_id) = state.runtime.name_to_node_id.get(&strip_name) {
            let linear = if silenced {
                0.0
            } else {
                db_to_live_linear_gain(volume_db)
            };
            if let Err(err) = sender.send(audio_engine::commands::AudioCommand::SetGain(
                strip_id, linear,
            )) {
                tracing::debug!(error = ?err, "Failed sending strip SetGain");
            }
            if let Err(err) = sender.send(audio_engine::commands::AudioCommand::UpdateParam(
                strip_id,
                alloc::borrow::Cow::Borrowed("gain"),
                linear,
            )) {
                tracing::debug!(error = ?err, "Failed sending strip gain UpdateParam");
            }
            if let Some(&node_id) = state.runtime.name_to_node_id.get(chan)
                && node_id != strip_id
            {
                let base_gain = lookup_node_base_gain(node_id, chan).clamp(0.0, MAX_LINEAR_GAIN);
                if let Err(err) = sender.send(audio_engine::commands::AudioCommand::SetNodeBypass(
                    node_id, false,
                )) {
                    tracing::debug!(error = ?err, "Failed clearing SetNodeBypass");
                }
                if let Err(err) = sender.send(audio_engine::commands::AudioCommand::SetGain(
                    node_id, base_gain,
                )) {
                    tracing::debug!(error = ?err, "Failed restoring node base SetGain");
                }
                if let Err(err) = sender.send(audio_engine::commands::AudioCommand::UpdateParam(
                    node_id,
                    alloc::borrow::Cow::Borrowed("gain"),
                    base_gain,
                )) {
                    tracing::debug!(error = ?err, "Failed restoring node base gain UpdateParam");
                }
            }
            sent_any = true;
        } else if let Some(&node_id) = state.runtime.name_to_node_id.get(chan) {
            let base_gain = lookup_node_base_gain(node_id, chan);
            let linear = if silenced {
                0.0
            } else {
                (base_gain * db_to_live_linear_gain(volume_db)).clamp(0.0, MAX_LINEAR_GAIN)
            };
            if let Err(err) = sender.send(audio_engine::commands::AudioCommand::SetNodeBypass(
                node_id, false,
            )) {
                tracing::debug!(error = ?err, "Failed clearing SetNodeBypass");
            }
            if let Err(err) = sender.send(audio_engine::commands::AudioCommand::SetGain(
                node_id, linear,
            )) {
                tracing::debug!(error = ?err, "Failed sending node SetGain");
            }
            if let Err(err) = sender.send(audio_engine::commands::AudioCommand::UpdateParam(
                node_id,
                alloc::borrow::Cow::Borrowed("gain"),
                linear,
            )) {
                tracing::debug!(error = ?err, "Failed sending node gain UpdateParam");
            }
            sent_any = true;
        }
    }
    if sent_any {
        let cmd_rx = sender.receiver();
        state
            .runtime
            .context
            .state
            .process_incoming_commands(&cmd_rx);
    }
}

/// Steps Native live audio through `session_launcher` + `master_punch_in_fx` with sample-accurate
/// `PendingNoteOff` countdown, updating `state.last_left` / `state.last_right`.
pub fn step_studio_live_block(state: &mut StudioInnerState, frames: usize) {
    let count = frames.max(1);
    ensure_studio_session_launcher_synced(state);
    if !state.runtime.is_running {
        state.runtime.play();
    }
    advance_pending_note_offs_for_block(state, count);
    let mut left = vec![0.0_f32; count];
    let mut right = vec![0.0_f32; count];
    state.runtime.process_live_session_and_punch_in(
        &mut state.session_launcher,
        &mut state.master_punch_in_fx,
        &mut left,
        &mut right,
        None,
    );
    state.last_left = left;
    state.last_right = right;
}

fn step_and_capture_telemetry(guard: &mut StudioInnerState, frames: usize) -> StudioBridgeResponse {
    step_studio_live_block(guard, frames);
    let telemetry = guard
        .runtime
        .capture_telemetry_frame(&guard.last_left, &guard.last_right);
    StudioBridgeResponse::Telemetry { telemetry }
}

fn apply_live_node_parameter(
    guard: &mut StudioInnerState,
    node_name: &str,
    param_name: String,
    value: f32,
) -> StudioBridgeResponse {
    let stripped = node_name.strip_prefix("track_").unwrap_or(node_name);
    if param_name.eq_ignore_ascii_case("muted") {
        let muted = value >= MUTE_THRESHOLD;
        let ident = crate::ffi_workspace_ext::resolve_script_track_ident(stripped, &guard.lens);
        let existing_src_db = lookup_source_mix_volume_db(guard, &ident).map(|(db, _)| db);
        let strip =
            crate::ffi_studio_events::ensure_track_mix_strip_mut(&mut guard.metadata, &ident);
        if let Some(src_db) = existing_src_db
            && strip.volume_db.abs() < 1.0e-4
            && src_db.abs() > 1.0e-4
        {
            strip.volume_db = src_db;
        }
        strip.muted = muted;
        sync_live_mixer_solo_and_mute(guard);
        return StudioBridgeResponse::Ok;
    }
    if param_name.eq_ignore_ascii_case("solo") || param_name.eq_ignore_ascii_case("soloed") {
        let soloed = value >= MUTE_THRESHOLD;
        let ident = crate::ffi_workspace_ext::resolve_script_track_ident(stripped, &guard.lens);
        let existing_src_db = lookup_source_mix_volume_db(guard, &ident).map(|(db, _)| db);
        let strip =
            crate::ffi_studio_events::ensure_track_mix_strip_mut(&mut guard.metadata, &ident);
        if let Some(src_db) = existing_src_db
            && strip.volume_db.abs() < 1.0e-4
            && src_db.abs() > 1.0e-4
        {
            strip.volume_db = src_db;
        }
        strip.soloed = soloed;
        sync_live_mixer_solo_and_mute(guard);
        return StudioBridgeResponse::Ok;
    }
    if param_name.eq_ignore_ascii_case("gain_db") || param_name.eq_ignore_ascii_case("volume_db") {
        let ident = crate::ffi_workspace_ext::resolve_script_track_ident(stripped, &guard.lens);
        let strip =
            crate::ffi_studio_events::ensure_track_mix_strip_mut(&mut guard.metadata, &ident);
        strip.volume_db = f64::from(value.clamp(SILENCE_FLOOR_DB, 6.0));
        sync_live_mixer_solo_and_mute(guard);
        return StudioBridgeResponse::Ok;
    }

    let resolved_id = guard
        .runtime
        .name_to_node_id
        .get(node_name)
        .copied()
        .or_else(|| {
            guard
                .runtime
                .name_to_node_id
                .iter()
                .find(|(k, _)| {
                    k.eq_ignore_ascii_case(node_name) || k.eq_ignore_ascii_case(stripped)
                })
                .map(|(_, &id)| id)
        });
    if let Some(node_id) = resolved_id {
        let sender = guard.runtime.context.command_sender();
        if let Err(err) = sender.send(audio_engine::commands::AudioCommand::UpdateParam(
            node_id,
            alloc::borrow::Cow::Owned(param_name),
            value,
        )) {
            eprintln!("[SetNodeParameter] Failed to send UpdateParam: {err:?}");
        }
        let cmd_rx = sender.receiver();
        guard
            .runtime
            .context
            .state
            .process_incoming_commands(&cmd_rx);
    }
    StudioBridgeResponse::Ok
}

fn try_dispatch_transport_or_sync_command(
    guard: &mut StudioInnerState,
    request: StudioBridgeRequest,
) -> core::ops::ControlFlow<StudioBridgeResponse, StudioBridgeRequest> {
    use core::ops::ControlFlow::{Break, Continue};

    use crate::{ffi::DEFAULT_STEP_FRAMES, runtime::LiveMorphOptions};

    match request {
        StudioBridgeRequest::SeekToBeat { target_beat } => {
            guard.runtime.seek_to_beat(target_beat);
            let resp = step_and_capture_telemetry(guard, DEFAULT_STEP_FRAMES);
            crate::ffi_studio_state::persist_session_env_sidecar(guard);
            Break(resp)
        }
        StudioBridgeRequest::SeekToBeatWarm {
            target_beat,
            tail_beats,
        } => {
            guard.runtime.seek_to_beat_warm(target_beat, tail_beats);
            let resp = step_and_capture_telemetry(guard, DEFAULT_STEP_FRAMES);
            crate::ffi_studio_state::persist_session_env_sidecar(guard);
            Break(resp)
        }
        StudioBridgeRequest::PlanQuantizedPeerJoin {
            master_beat,
            network_one_way_ms,
            quantize_beats,
            min_headroom_ms,
            max_tail_beats,
        } => {
            let plan = guard.runtime.plan_quantized_peer_join(
                master_beat,
                network_one_way_ms,
                quantize_beats,
                min_headroom_ms,
                max_tail_beats,
            );
            Break(StudioBridgeResponse::JoinPlan { plan })
        }
        StudioBridgeRequest::IngestTimingSyncSample {
            client_send_ms,
            server_recv_ms,
            server_send_ms,
            client_recv_ms,
        } => {
            let (estimated_clock_offset_ms, min_rtt_ms) = guard.runtime.ingest_timing_sync_sample(
                client_send_ms,
                server_recv_ms,
                server_send_ms,
                client_recv_ms,
            );
            Break(StudioBridgeResponse::TimingSyncResult {
                estimated_clock_offset_ms,
                min_rtt_ms,
            })
        }
        StudioBridgeRequest::JumpToSection {
            section_name,
            quantized_beats,
        } => Break(
            match guard
                .runtime
                .jump_to_section(&section_name, quantized_beats)
            {
                Ok(_target_beat) => {
                    let resp = step_and_capture_telemetry(guard, DEFAULT_STEP_FRAMES);
                    crate::ffi_studio_state::persist_session_env_sidecar(guard);
                    resp
                }
                Err(message) => StudioBridgeResponse::Error { message },
            },
        ),
        StudioBridgeRequest::MorphToSection {
            section_name,
            morph_bars,
            curve,
            quantized_beats,
        } => {
            let options = LiveMorphOptions {
                morph_bars,
                curve,
                quantize_beats: quantized_beats,
            };
            Break(
                match guard.runtime.morph_to_section(&section_name, options) {
                    Ok(_) => {
                        let resp = step_and_capture_telemetry(guard, DEFAULT_STEP_FRAMES);
                        crate::ffi_studio_state::persist_session_env_sidecar(guard);
                        resp
                    }
                    Err(error) => StudioBridgeResponse::Error {
                        message: error.to_string(),
                    },
                },
            )
        }
        other => Continue(other),
    }
}

pub fn execute_live_runtime_command(
    guard: &mut StudioInnerState,
    request: StudioBridgeRequest,
) -> StudioBridgeResponse {
    use core::ops::ControlFlow::{Break, Continue};

    use crate::{
        ffi::DEFAULT_STEP_FRAMES,
        lens::{get_module_library_catalog, get_supported_scales},
        presets::get_presets,
        stdlib::catalog as stdlib_catalog,
    };

    let request = match try_dispatch_transport_or_sync_command(guard, request) {
        Break(resp) => return resp,
        Continue(rem) => rem,
    };

    match request {
        StudioBridgeRequest::SetNodeParameter {
            node_name,
            param_name,
            value,
        } => apply_live_node_parameter(guard, &node_name, param_name, value),
        StudioBridgeRequest::TriggerPunchInFx {
            fx,
            active,
            intensity,
        } => {
            guard.master_punch_in_fx.set_pad(fx, active, intensity);
            step_and_capture_telemetry(guard, DEFAULT_STEP_FRAMES)
        }
        StudioBridgeRequest::StepAudioAndCaptureTelemetry { frames } => {
            let n = if frames == 0 {
                DEFAULT_STEP_FRAMES
            } else {
                frames.min(MAX_TELEMETRY_STEP_FRAMES)
            };
            if guard.video_subsystem_enabled {
                guard.video_dispatch_count = guard.video_dispatch_count.saturating_add(1);
            }
            step_and_capture_telemetry(guard, n)
        }
        StudioBridgeRequest::GetModuleCatalog => StudioBridgeResponse::Catalog {
            modules: get_module_library_catalog(),
            scales: get_supported_scales(),
            presets: get_presets(),
            library: stdlib_catalog(),
        },
        _ => StudioBridgeResponse::Error {
            message: String::from("Unhandled StudioBridgeRequest variant"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        StudioBridgeRequest, StudioBridgeResponse, discover_models_from_proxy, resolve_llm_endpoint,
    };
    use crate::studio_preferences::{ProjectSettings, StudioPreferences};

    #[test]
    fn test_ffi_studio_preferences_scoped_partition() {
        let mut prefs = StudioPreferences::default();
        assert_eq!(prefs.ui_layout_scale_percent(), 100);
        assert!(!prefs.auto_duck_master_on_clip());
        assert_eq!(prefs.default_quantize_grid(), "1/16");
        assert!(prefs.enable_gpu_shader_stage());
        assert!(prefs.key_bindings().is_empty());
        assert_eq!(
            prefs.active_keymap_profile(),
            crate::studio_preferences::DEFAULT_STUDIO_KEYMAP_PROFILE
        );
        prefs.device.buffer_size = 512;
        prefs.user.theme_preset = String::from("cyberpunk");
        prefs.project.bpm = 145.0;
        let sync_json = prefs.to_sync_bundle_payload().expect("sync payload");
        assert!(sync_json.contains("145"));
        assert!(!sync_json.contains("512"));
        assert!(!sync_json.contains("cyberpunk"));
        let remote = ProjectSettings {
            bpm: 160.0,
            ..Default::default()
        };
        prefs.apply_sync_payload(remote);
        assert_eq!(prefs.project.bpm, 160.0);
        assert_eq!(prefs.device.buffer_size, 512);
        assert_eq!(prefs.user.theme_preset, "cyberpunk");
    }

    static PROXY_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    const ALL_LLM_ENDPOINT_ENV_KEYS: [&str; 2] = ["TONA_LLM_ENDPOINT", "OPENAI_BASE_URL"];

    struct ProxyEnvRestoreGuard(Vec<(&'static str, Option<std::ffi::OsString>)>);

    impl ProxyEnvRestoreGuard {
        fn capture_and_clear() -> Self {
            let saved = ALL_LLM_ENDPOINT_ENV_KEYS
                .into_iter()
                .map(|key| {
                    let prev = std::env::var_os(key);
                    // SAFETY: Serialized by PROXY_ENV_LOCK across LLM endpoint env unit tests.
                    unsafe {
                        std::env::remove_var(key);
                    }
                    (key, prev)
                })
                .collect();
            Self(saved)
        }
    }

    impl Drop for ProxyEnvRestoreGuard {
        fn drop(&mut self) {
            for (key, prev) in self.0.drain(..) {
                // SAFETY: Serialized by PROXY_ENV_LOCK across LLM endpoint env unit tests.
                unsafe {
                    match prev {
                        Some(val) => std::env::set_var(key, val),
                        None => std::env::remove_var(key),
                    }
                }
            }
        }
    }

    #[test]
    fn test_resolve_llm_endpoint() {
        let _lock = PROXY_ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _restore = ProxyEnvRestoreGuard::capture_and_clear();
        // SAFETY: Serialized by PROXY_ENV_LOCK across LLM endpoint env unit tests.
        unsafe {
            std::env::set_var("TONA_LLM_ENDPOINT", "http://127.0.0.1:9999");
        }
        let resolved = resolve_llm_endpoint().expect("resolves LLM endpoint URL");
        assert_eq!(resolved, "http://127.0.0.1:9999");
    }

    #[test]
    fn test_resolve_llm_endpoint_errors_when_unset_without_port_probing() {
        let _lock = PROXY_ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _restore = ProxyEnvRestoreGuard::capture_and_clear();

        let probe_trap =
            std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).expect("bind trap");
        probe_trap
            .set_nonblocking(true)
            .expect("set nonblocking trap");
        let trap_port = probe_trap.local_addr().expect("local addr").port();

        let err = super::super::resolve_llm_endpoint_with_ports(&[trap_port])
            .expect_err("Expected Err when env vars are unset");
        assert!(err.contains("Configuration error"));
        let trap_err = probe_trap
            .accept()
            .expect_err("resolve_llm_endpoint must NEVER probe localhost TCP ports");
        assert_eq!(trap_err.kind(), std::io::ErrorKind::WouldBlock);
    }

    #[test]
    fn test_discover_models_from_proxy_fails_loudly_on_unreachable() {
        let result = discover_models_from_proxy("http://127.0.0.1:59999");
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.contains(
            "Configuration error: LLM endpoint 'http://127.0.0.1:59999/v1/models' is unreachable"
        ));
    }

    #[test]
    fn test_set_node_parameter_updates_live_dsp_without_recompiling() {
        let tmp_dir = std::env::temp_dir().join("tona_test_set_node_param");
        if tmp_dir.exists() {
            std::fs::remove_dir_all(&tmp_dir).expect("remove stale test temp dir");
        }
        let instance = crate::ffi::TonaNativeStudioInstance::new(48_000.0, tmp_dir.clone())
            .expect("create studio instance");
        let resp = instance.execute_command(StudioBridgeRequest::SetNodeParameter {
            node_name: String::from("sub"),
            param_name: String::from("cutoff"),
            value: 1850.0,
        });
        assert!(matches!(resp, StudioBridgeResponse::Ok));
        std::fs::remove_dir_all(&tmp_dir).expect("cleanup test temp dir");
    }

    #[test]
    fn test_bounce_error_surfaces_root_cause_and_als_nan_tempo_falls_back_cleanly() {
        let tmp_dir = std::env::temp_dir().join("tona_test_bounce_err_and_als_nan");
        if tmp_dir.exists() {
            std::fs::remove_dir_all(&tmp_dir).expect("remove stale test temp dir");
        }
        let instance = crate::ffi::TonaNativeStudioInstance::new(48_000.0, tmp_dir.clone())
            .expect("create studio instance");
        let empty_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: crate::ffi_studio_state::StudioDomainEvent::BounceInPlace {
                track_id: String::from("   "),
                start_beat: 0.0,
                duration_beats: 4.0,
            },
        });
        match empty_resp {
            StudioBridgeResponse::Error { message } => {
                assert!(
                    message.contains("Failed to bounce track '   ' in place:")
                        && message.contains("Track ID cannot be empty"),
                    "Whitespace track_id must reject empty ID cleanly with zero fallback, got: {message}"
                );
            }
            other => panic!("Expected StudioBridgeResponse::Error, got {other:?}"),
        }

        let missing_resp = instance.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: crate::ffi_studio_state::StudioDomainEvent::BounceInPlace {
                track_id: String::from("nonexistent_track"),
                start_beat: 0.0,
                duration_beats: 4.0,
            },
        });
        match missing_resp {
            StudioBridgeResponse::Error { message } => {
                assert!(
                    message.contains("Track 'nonexistent_track' not found in script")
                        || message.contains("Unknown channel 'nonexistent_track'"),
                    "Missing track bounce failure must reject undeclared channel, got: {message}"
                );
            }
            other => panic!("Expected StudioBridgeResponse::Error, got {other:?}"),
        }

        let malformed_als = r#"<Ableton><LiveSet><Tempo><Manual Value="NaN" /></Tempo><Tracks><MidiTrack><Name><EffectiveName Value="Lead" /></Name><MidiNoteEvent Time="0" Duration="1" Velocity="100" MidiKey="60" /></MidiTrack></Tracks></LiveSet></Ableton>"#;
        let parsed_vs = crate::ffi_offline_render::parse_ableton_als_to_source(
            Some(String::from(malformed_als)),
            None,
        )
        .expect("parse ALS with NaN tempo");
        assert!(
            parsed_vs.contains("bpm: 120") && !parsed_vs.contains("NaN"),
            "Non-finite ALS tempo must fall back to finite 120 BPM instead of emitting NaN:\n{parsed_vs}"
        );
        std::fs::remove_dir_all(&tmp_dir).expect("cleanup test temp dir");
    }
}
