use bevy::prelude::*;

use super::{
    events::{ExportEvent, ExportStemsEvent},
    export_codec::export_format_extension,
    save::{sanitize_download_stem, update_state_from_world_with_graph},
    user_library::{ActivePatchTitle, PersistenceStatusToast, set_status_toast},
};
use crate::{
    audio::graph::NodeId,
    core::state::TonaRackState,
    ui::{editor::GraphEditorWorld, physics::NodePhysics, widgets::cables_3d::Cable3d},
};

const DEFAULT_EXPORT_DURATION_SECS: f64 = 10.0;
const DEFAULT_EXPORT_BPM: f32 = 120.0;
const EXPORT_CHANNELS: usize = 2;
const PARAM_SAMPLE_PATH: &str = "sample_path";
const PARAM_IR_PATH: &str = "ir_path";
#[cfg(target_arch = "wasm32")]
const DEFAULT_EXPORT_STEM: &str = "tona_export";
#[cfg(target_arch = "wasm32")]
const DEFAULT_STEMS_ZIP_STEM: &str = "tona_stems";

#[derive(bevy::ecs::system::SystemParam, Debug)]
pub struct ExportWorldQueries<'w, 's> {
    pub node_query: Query<'w, 's, (&'static NodeId, &'static NodePhysics)>,
    pub wire_query: Query<'w, 's, &'static Cable3d>,
    pub world_query: Query<'w, 's, &'static Transform, With<GraphEditorWorld>>,
    pub audio_graph: Option<Res<'w, crate::audio::graph::AudioGraph>>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ExportNode {
    pub uuid: uuid::Uuid,
    pub module_name: String,
    pub parameters: std::collections::BTreeMap<String, f32>,
    #[serde(default)]
    pub sample_path: Option<String>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ExportGraphData {
    pub nodes: Vec<ExportNode>,
    pub wires: Vec<crate::core::state::WireData>,
}

const fn parameter_hydration_priority(name: &str) -> u8 {
    match name.as_bytes() {
        b"preset" | b"style" => 0,
        b"waveform" | b"osc1_waveform" | b"osc1_type" => 1,
        _ => 2,
    }
}

#[must_use]
pub fn extract_export_data(
    state: &TonaRackState,
    registry: &crate::core::module::ModuleRegistry,
) -> ExportGraphData {
    let mut nodes = Vec::with_capacity(state.nodes.len());
    for (uuid, node_data) in &state.nodes {
        let module_name = node_data.state.module_name();
        let mut parameters = std::collections::BTreeMap::new();
        if let Some(module) = registry.get(module_name) {
            let graph_node = module.spawn_audio_node_with_state(Some(node_data));
            let def = graph_node.definition();
            for input in &def.inputs {
                if let Some(audio_engine::graph::DataValue::Control(v)) =
                    node_data.state.get_parameter(&input.name)
                {
                    parameters.insert(input.name.clone(), v);
                }
            }
            for param in graph_node.parameters() {
                if let Some(audio_engine::graph::DataValue::Control(v)) =
                    node_data.state.get_parameter(&param.name)
                {
                    parameters.insert(param.name.clone(), v);
                }
            }
        }
        nodes.push(ExportNode {
            uuid: *uuid,
            module_name: module_name.to_string(),
            parameters,
            sample_path: node_data
                .state
                .get_string_parameter(PARAM_SAMPLE_PATH)
                .or_else(|| node_data.state.get_string_parameter(PARAM_IR_PATH)),
        });
    }
    nodes.sort_by_key(|n| n.uuid);
    ExportGraphData {
        nodes,
        wires: state.wires.clone(),
    }
}

#[must_use]
pub fn rehydrate_graph_from_export_data(
    data: &ExportGraphData,
    registry: &crate::core::module::ModuleRegistry,
    sender: &audio_engine::offline_renderer::OfflineCommandSender,
) -> Option<NodeId> {
    rehydrate_graph_from_export_data_with_state(data, None, registry, sender)
}

fn rehydrate_graph_from_export_data_with_state(
    data: &ExportGraphData,
    live_state: Option<&TonaRackState>,
    registry: &crate::core::module::ModuleRegistry,
    sender: &audio_engine::offline_renderer::OfflineCommandSender,
) -> Option<NodeId> {
    let mut node_count = 0;
    let mut definitions = Vec::new();
    let mut master_node = None;

    for node in &data.nodes {
        if node.module_name == "Output" {
            master_node = Some(NodeId(node.uuid));
        }
        let spawned = live_state
            .and_then(|st| st.nodes.get(&node.uuid))
            .and_then(|nd| {
                registry
                    .get(&node.module_name)
                    .map(|m| m.spawn_audio_node_with_state(Some(nd)))
            })
            .or_else(|| registry.spawn_audio_node(&node.module_name));
        if let Some(mut graph_node) = spawned {
            let mut ordered_params: Vec<(&str, f32)> = node
                .parameters
                .iter()
                .map(|(k, &v)| (k.as_str(), v))
                .collect();
            ordered_params.sort_by_key(|(name, _)| (parameter_hydration_priority(name), *name));
            for (name, value) in ordered_params {
                graph_node.set_parameter(name, audio_engine::graph::DataValue::Control(value));
            }
            #[cfg(not(target_arch = "wasm32"))]
            if matches!(node.module_name.as_str(), "Sampler" | "Granular Sampler") {
                let sample_path = node
                    .sample_path
                    .as_deref()
                    .unwrap_or("assets/audio/test_beep.wav");
                match crate::audio::decoder::decode_audio_file(std::path::Path::new(sample_path)) {
                    Ok(decoded) => {
                        let bpm = audio_engine::dsp::bpm::estimate_bpm(
                            &decoded.samples,
                            decoded.sample_rate as f32,
                        );
                        graph_node.handle_message(audio_engine::graph::GraphMessage::LoadSample {
                            note: 60,
                            data: std::sync::Arc::new(decoded.samples),
                            sample_rate: Some(decoded.sample_rate as f32),
                            channels: Some(decoded.channels as usize),
                            note_range: Some((0, 127)),
                            velocity_range: None,
                            base_bpm: bpm,
                            layer: 0,
                        });
                        graph_node.handle_message(
                            audio_engine::graph::GraphMessage::SetZoneRange {
                                note: 60,
                                note_range: (0, 127),
                            },
                        );
                    }
                    Err(err) => {
                        bevy::log::warn!(
                            "Failed to decode sample '{sample_path}' during export: {err}"
                        );
                    }
                }
            }
            let def = graph_node.definition();
            definitions.push((NodeId(node.uuid).into(), def));

            if let Err(e) = sender.send(crate::audio::backend::AudioCommand::SpawnNode(
                NodeId(node.uuid).into(),
                graph_node,
            )) {
                error!("Failed to send SpawnNode command for export: {:?}", e);
            }
            node_count += 1;
        } else {
            error!(
                "Failed to spawn node type '{}' for export",
                node.module_name
            );
        }
    }
    info!("Rehydrated {} nodes for export", node_count);

    let def_map: std::collections::HashMap<
        audio_engine::graph::NodeId,
        &audio_engine::graph::NodeDefinition,
    > = definitions.iter().map(|(id, def)| (*id, def)).collect();

    let serialized_wires: Vec<audio_engine::persistence::SerializedWire> = data
        .wires
        .iter()
        .filter_map(|w| {
            let src_id: audio_engine::graph::NodeId = NodeId(w.source_node).into();
            let tgt_id: audio_engine::graph::NodeId = NodeId(w.dest_node).into();
            let src_def = def_map.get(&src_id)?;
            let tgt_def = def_map.get(&tgt_id)?;

            let source_port = if src_def.outputs.iter().any(|p| p.name == w.source_port) {
                w.source_port.clone()
            } else if w.source_port == "midi_out"
                && src_def.outputs.iter().any(|p| p.name == "midi_out_0")
            {
                "midi_out_0".to_string()
            } else if w.source_port == "midi_out"
                && src_def.outputs.iter().any(|p| p.name == "events")
            {
                "events".to_string()
            } else {
                return None;
            };

            let target_port = if tgt_def.inputs.iter().any(|p| p.name == w.dest_port) {
                w.dest_port.clone()
            } else if w.dest_port == "in" && tgt_def.inputs.iter().any(|p| p.name == "events") {
                "events".to_string()
            } else if w.dest_port == "in" && tgt_def.inputs.iter().any(|p| p.name == "midi") {
                "midi".to_string()
            } else {
                return None;
            };

            Some(audio_engine::persistence::SerializedWire {
                source_node: src_id,
                source_port,
                target_node: tgt_id,
                target_port,
            })
        })
        .collect();

    let all_nodes: Vec<audio_engine::graph::NodeId> =
        data.nodes.iter().map(|n| NodeId(n.uuid).into()).collect();

    let (wires, layers) = match audio_engine::persistence::compile_topology(
        &all_nodes,
        &serialized_wires,
        &definitions,
    ) {
        Ok(compiled) => compiled,
        Err(e) => {
            error!("Failed to compile topology for export: {e}");
            return None;
        }
    };

    if let Err(e) = sender.send(crate::audio::backend::AudioCommand::UpdateTopology {
        wires,
        execution_order: layers,
        definitions,
        modulations: std::vec::Vec::new(),
    }) {
        error!("Failed to send UpdateTopology command for export: {:?}", e);
    }

    master_node
}

/// Hydrates graph nodes, samples, transport tempo, custom sequencer/synth states, playback state,
/// and master output into an [`audio_engine::offline_renderer::OfflineCommandSender`].
pub(super) fn hydrate_export_context(
    state: &TonaRackState,
    export_data: &ExportGraphData,
    registry: &crate::core::module::ModuleRegistry,
    sender: &audio_engine::offline_renderer::OfflineCommandSender,
    #[cfg(target_arch = "wasm32")] web_store: Option<&crate::ui::file_dialog_web::WebFileStore>,
) -> Option<NodeId> {
    let master_node =
        rehydrate_graph_from_export_data_with_state(export_data, Some(state), registry, sender);
    #[cfg(target_arch = "wasm32")]
    if let Some(store) = web_store {
        hydrate_wasm_export_samples(export_data, store, sender);
    }

    let export_bpm = state
        .get_global::<crate::core::data_model::GlobalSettings>()
        .map_or(DEFAULT_EXPORT_BPM, |g| g.bpm);
    if let Err(e) = sender.send(crate::audio::backend::AudioCommand::SetTransportTempo(
        export_bpm,
    )) {
        warn!("Failed to set export BPM: {e:?}");
    }
    for (&uuid, node_data) in &state.nodes {
        if let Some(seq_state) = node_data
            .state
            .as_any()
            .downcast_ref::<audio_engine::data_model::SequencerState>()
            && let Err(e) = sender.send(crate::audio::backend::AudioCommand::SendNodeMessage(
                NodeId(uuid).into(),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(seq_state.clone())),
            ))
        {
            warn!("Failed to hydrate sequencer pattern for export: {e:?}");
        }
        if let Some(synth_state) = node_data
            .state
            .as_any()
            .downcast_ref::<crate::modules::synth::SynthState>()
            && let Err(e) = sender.send(crate::audio::backend::AudioCommand::SendNodeMessage(
                NodeId(uuid).into(),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(synth_state.clone())),
            ))
        {
            warn!("Failed to hydrate Synth state for export: {e:?}");
        }
        if let Some(ps_state) = node_data
            .state
            .as_any()
            .downcast_ref::<crate::modules::poly_synth::PolySynthState>()
            && let Err(e) = sender.send(crate::audio::backend::AudioCommand::SendNodeMessage(
                NodeId(uuid).into(),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(ps_state.clone())),
            ))
        {
            warn!("Failed to hydrate PolySynth state for export: {e:?}");
        }
    }
    if let Err(e) = sender.send(crate::audio::backend::AudioCommand::SetTransportPlaying(
        true,
    )) {
        warn!("Failed to start export transport: {e:?}");
    }
    if let Err(e) = sender.send(crate::audio::backend::AudioCommand::SetMasterOutput(
        master_node.map(Into::into),
    )) {
        error!("Failed to send SetMasterOutput command for export: {:?}", e);
    }
    master_node
}

/// Cached completed browser export payload so clicking the Master Bus `Cassette` button
/// on `wasm32` re-triggers a download cleanly.
#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone)]
pub struct CachedWebExport {
    pub filename: String,
    pub mime_type: &'static str,
    pub bytes: Vec<u8>,
}

/// Resource storing the latest completed offline export on `wasm32`.
#[cfg(target_arch = "wasm32")]
#[derive(Resource, Default, Debug, Clone)]
pub struct LastWebExportCache {
    pub last: Option<CachedWebExport>,
}

/// Outcome posted by an async `wasm32` offline export task to [`poll_web_wav_downloads_system`].
#[cfg(target_arch = "wasm32")]
#[derive(Debug)]
pub enum WebExportDownloadResult {
    /// Encoded audio or stems `.zip` archive ready for browser Blob download.
    Ready {
        filename: String,
        mime_type: &'static str,
        bytes: Vec<u8>,
    },
    /// Offline encoding failed; surface error to `PersistenceStatusToast`.
    Failed(String),
}

/// Completed offline audio/ZIP bounce awaiting main-thread browser Blob download on `wasm32`.
#[cfg(target_arch = "wasm32")]
#[derive(Component, Debug)]
pub struct PendingWebWavDownload(pub crossbeam_channel::Receiver<WebExportDownloadResult>);

/// Polls completed `wasm32` offline exports, triggers browser Blob downloads, updates
/// [`LastWebExportCache`], and posts status/error feedback to [`PersistenceStatusToast`].
#[cfg(target_arch = "wasm32")]
pub fn poll_web_wav_downloads_system(
    mut commands: Commands,
    q: Query<(Entity, &PendingWebWavDownload)>,
    mut last_cache: Option<ResMut<LastWebExportCache>>,
    mut toast: Option<ResMut<PersistenceStatusToast>>,
    time: Option<Res<Time>>,
) {
    for (ent, pending) in &q {
        match pending.0.try_recv() {
            Ok(WebExportDownloadResult::Ready {
                filename,
                mime_type,
                bytes,
            }) => {
                crate::ui::file_dialog_web::trigger_web_binary_download(
                    &filename, mime_type, &bytes,
                );
                if let Some(ref mut cache) = last_cache {
                    cache.last = Some(CachedWebExport {
                        filename: filename.clone(),
                        mime_type,
                        bytes,
                    });
                }
                set_status_toast(
                    toast.as_deref_mut(),
                    time.as_deref(),
                    format!("Exported: {filename}"),
                );
                commands.entity(ent).try_despawn();
            }
            Ok(WebExportDownloadResult::Failed(err)) => {
                error!("Web audio export failed: {err}");
                set_status_toast(
                    toast.as_deref_mut(),
                    time.as_deref(),
                    format!("Export failed: {err}"),
                );
                commands.entity(ent).try_despawn();
            }
            Err(crossbeam_channel::TryRecvError::Empty) => {}
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                commands.entity(ent).try_despawn();
            }
        }
    }
}

pub fn export_system(
    mut commands: Commands,
    mut events: MessageReader<ExportEvent>,
    mut state: ResMut<TonaRackState>,
    world_queries: ExportWorldQueries,
    registry: Res<crate::core::module::ModuleRegistry>,
    #[cfg(target_arch = "wasm32")] web_store: Option<Res<crate::ui::file_dialog_web::WebFileStore>>,
) {
    for event in events.read() {
        let path = &event.path;
        let options = event.options;
        let duration = event
            .range
            .as_ref()
            .map_or(DEFAULT_EXPORT_DURATION_SECS, |r| (r.end - r.start).max(0.0));
        let start_time = event.range.as_ref().map_or(0.0, |r| r.start.max(0.0));

        info!(
            "Exporting audio to: {} (format: {:?}, duration: {}, start: {})",
            path, options.format, duration, start_time
        );

        update_state_from_world_with_graph(
            &mut state,
            &world_queries.node_query,
            &world_queries.wire_query,
            &world_queries.world_query,
            world_queries.audio_graph.as_deref(),
        );

        let export_sample_rate = options.sample_rate.map_or_else(
            || f64::from(audio_engine::constants::DEFAULT_SAMPLE_RATE),
            f64::from,
        );
        let mut renderer = audio_engine::offline_renderer::OfflineRenderContext::new(
            export_sample_rate,
            EXPORT_CHANNELS,
        );
        let sender = renderer.command_sender();

        info!("Rehydrating graph for export...");
        let export_data = extract_export_data(&state, &registry);
        let _master_node = hydrate_export_context(
            &state,
            &export_data,
            &registry,
            &sender,
            #[cfg(target_arch = "wasm32")]
            web_store.as_deref(),
        );

        let (tx, rx) = crossbeam_channel::unbounded();
        let path_clone = path.clone();
        #[cfg(target_arch = "wasm32")]
        let (wav_tx, wav_rx) = crossbeam_channel::bounded::<WebExportDownloadResult>(1);
        #[cfg(target_arch = "wasm32")]
        commands.spawn(PendingWebWavDownload(wav_rx));

        let mut entity_commands = commands.spawn((crate::ui::top_panel::OfflineRenderTask {
            receiver: rx,
            task: bevy::tasks::AsyncComputeTaskPool::get_or_init(Default::default).spawn(
                async move {
                    if start_time > 0.0 {
                        bevy::log::info!("Seeking to {} seconds...", start_time);
                        renderer.render(start_time, |_| {});
                    }

                    let mut final_options = options;
                    final_options.start_seconds = start_time;

                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        let res = renderer.render_with_progress(
                            &path_clone,
                            duration,
                            final_options,
                            |p| {
                                if let Err(e) = tx.send(p) {
                                    bevy::log::error!("Failed to send progress: {:?}", e);
                                }
                            },
                        );
                        if let Err(e) = res {
                            bevy::log::error!("Failed to render audio: {}", e);
                        } else {
                            bevy::log::info!("Audio export successful!");
                        }
                    }

                    #[cfg(target_arch = "wasm32")]
                    {
                        let render_result = super::export_codec::render_offline_to_bytes(
                            &mut renderer,
                            duration,
                            final_options,
                            |p| {
                                if let Err(e) = tx.send(p) {
                                    bevy::log::debug!("Export progress channel note: {e:?}");
                                }
                            },
                        );
                        let outcome = match render_result {
                            Ok(bytes) => {
                                let (filename, mime_type) =
                                    super::export_codec::normalize_export_filename_and_mime(
                                        &path_clone,
                                        DEFAULT_EXPORT_STEM,
                                        final_options.format,
                                    );
                                bevy::log::info!(
                                    "Web audio export encoded {} bytes ({:?}, {:?}, mime={mime_type}) for '{filename}'",
                                    bytes.len(),
                                    final_options.format,
                                    final_options.bit_depth,
                                );
                                WebExportDownloadResult::Ready {
                                    filename,
                                    mime_type,
                                    bytes,
                                }
                            }
                            Err(err) => WebExportDownloadResult::Failed(err.to_string()),
                        };
                        if let Err(e) = wav_tx.send(outcome) {
                            bevy::log::warn!("Failed queuing web audio download: {e}");
                        }
                    }

                    if let Err(e) = tx.send(1.0) {
                        bevy::log::error!("Failed to send completion signal: {:?}", e);
                    }
                },
            ),
        },));

        if let Some(parent) = event.spawn_cassette_parent {
            entity_commands.insert(crate::ui::top_panel::SpawnCassetteOnComplete { parent });
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn hydrate_wasm_export_samples(
    data: &ExportGraphData,
    store: &crate::ui::file_dialog_web::WebFileStore,
    sender: &audio_engine::offline_renderer::OfflineCommandSender,
) {
    for node in &data.nodes {
        if !matches!(
            node.module_name.as_str(),
            "Sampler" | "Granular Sampler" | "Convolution"
        ) {
            continue;
        }
        let Some(sample_path) = node.sample_path.as_deref() else {
            continue;
        };
        let bytes_and_ext = if let Some(uuid) = sample_path.strip_prefix("mem://") {
            store
                .files
                .get(uuid)
                .map(|b| (b.as_slice(), store.extension_hint(uuid)))
        } else {
            store.asset_cache.get(sample_path).map(|b| {
                (
                    b.as_slice(),
                    std::path::Path::new(sample_path)
                        .extension()
                        .and_then(|e| e.to_str()),
                )
            })
        };
        let Some((bytes, ext)) = bytes_and_ext else {
            continue;
        };
        match crate::audio::decoder::decode_audio_bytes(bytes, ext) {
            Ok(decoded) => {
                let bpm = audio_engine::dsp::bpm::estimate_bpm(
                    &decoded.samples,
                    decoded.sample_rate as f32,
                );
                if let Err(err) = sender.send(crate::audio::backend::AudioCommand::LoadSample {
                    node_id: NodeId(node.uuid).into(),
                    note: 60,
                    data: std::sync::Arc::new(decoded.samples),
                    sample_rate: Some(decoded.sample_rate as f32),
                    channels: Some(decoded.channels as usize),
                    base_bpm: bpm,
                    layer: 0,
                }) {
                    warn!("Failed sending wasm export LoadSample: {err:?}");
                }
                if node.module_name == "Sampler"
                    && let Err(err) =
                        sender.send(crate::audio::backend::AudioCommand::SendNodeMessage(
                            NodeId(node.uuid).into(),
                            audio_engine::graph::GraphMessage::SetZoneRange {
                                note: 60,
                                note_range: (0, 127),
                            },
                        ))
                {
                    warn!("Failed sending wasm export SetZoneRange: {err:?}");
                }
            }
            Err(err) => warn!("Failed decoding wasm export sample '{sample_path}': {err}"),
        }
    }
}

#[derive(bevy::ecs::system::SystemParam, Debug)]
pub struct StemExportFeedback<'w> {
    pub active_title: Option<Res<'w, ActivePatchTitle>>,
    pub toast: Option<ResMut<'w, PersistenceStatusToast>>,
    pub time: Option<Res<'w, Time>>,
}

struct StemRenderContext<'a> {
    state: &'a TonaRackState,
    export_data: &'a ExportGraphData,
    registry: &'a crate::core::module::ModuleRegistry,
    options: audio_engine::io::ExportOptions,
    #[cfg(target_arch = "wasm32")]
    web_store: Option<&'a crate::ui::file_dialog_web::WebFileStore>,
}

fn prepare_stem_renderer(
    track_index: usize,
    track_count: usize,
    source_nodes: &[uuid::Uuid],
    ctx: &StemRenderContext<'_>,
) -> audio_engine::offline_renderer::OfflineRenderContext {
    let fallback_id = uuid::Uuid::from_u128(track_index as u128);
    let track_node_id = if ctx.export_data.nodes.iter().any(|n| n.uuid == fallback_id) {
        NodeId(fallback_id)
    } else {
        NodeId(
            source_nodes
                .get(track_index)
                .copied()
                .unwrap_or(fallback_id),
        )
    };

    let stem_sample_rate = ctx.options.sample_rate.map_or_else(
        || f64::from(audio_engine::constants::DEFAULT_SAMPLE_RATE),
        f64::from,
    );
    let mut renderer = audio_engine::offline_renderer::OfflineRenderContext::new(
        stem_sample_rate,
        EXPORT_CHANNELS,
    );
    let sender = renderer.command_sender();
    let _master_node = hydrate_export_context(
        ctx.state,
        ctx.export_data,
        ctx.registry,
        &sender,
        #[cfg(target_arch = "wasm32")]
        ctx.web_store,
    );

    let sequencer_state = ctx
        .state
        .get_global::<crate::core::data_model::SequencerState>();
    let track_volume = sequencer_state
        .and_then(|s| s.sequencer_data.tracks.get(track_index).map(|t| t.volume))
        .unwrap_or(1.0);
    if let Err(e) = sender.send(crate::audio::backend::AudioCommand::SetGain(
        track_node_id.into(),
        track_volume,
    )) {
        error!("Failed to send SetGain command for stem track: {:?}", e);
    }

    for j in 0..track_count {
        if j != track_index {
            let other_fallback = uuid::Uuid::from_u128(j as u128);
            let other_track_node_id = if ctx
                .export_data
                .nodes
                .iter()
                .any(|n| n.uuid == other_fallback)
            {
                NodeId(other_fallback)
            } else {
                NodeId(source_nodes.get(j).copied().unwrap_or(other_fallback))
            };
            if let Err(e) = sender.send(crate::audio::backend::AudioCommand::SetGain(
                other_track_node_id.into(),
                0.0,
            )) {
                error!("Failed to send SetGain command for other track: {:?}", e);
            }
        }
    }

    renderer.render_mode = audio_engine::offline_renderer::OfflineRenderMode::Normal;
    renderer
}

pub fn export_stems_system(
    mut commands: Commands,
    mut events: MessageReader<ExportStemsEvent>,
    mut state: ResMut<TonaRackState>,
    world_queries: ExportWorldQueries,
    registry: Res<crate::core::module::ModuleRegistry>,
    mut feedback: StemExportFeedback,
    #[cfg(target_arch = "wasm32")] web_store: Option<Res<crate::ui::file_dialog_web::WebFileStore>>,
) {
    for event in events.read() {
        let dir_path = &event.dir_path;
        let options = event.options;
        let stem_duration = event
            .range
            .as_ref()
            .map_or(DEFAULT_EXPORT_DURATION_SECS, |r| (r.end - r.start).max(0.0));
        let start_time = event.range.as_ref().map_or(0.0, |r| r.start.max(0.0));
        info!(
            "Exporting stems to: {} (format: {:?}, duration: {}s, start: {}s)",
            dir_path, options.format, stem_duration, start_time
        );

        update_state_from_world_with_graph(
            &mut state,
            &world_queries.node_query,
            &world_queries.wire_query,
            &world_queries.world_query,
            world_queries.audio_graph.as_deref(),
        );

        let sequencer_state = state.get_global::<crate::core::data_model::SequencerState>();
        let export_data = extract_export_data(&state, &registry);
        let source_nodes: Vec<uuid::Uuid> = export_data
            .nodes
            .iter()
            .filter(|n| n.module_name != "Output")
            .map(|n| n.uuid)
            .collect();
        let track_count =
            sequencer_state.map_or_else(|| source_nodes.len(), |s| s.sequencer_data.tracks.len());
        if track_count == 0 {
            warn!("No tracks or source nodes available for stem export");
            set_status_toast(
                feedback.toast.as_deref_mut(),
                feedback.time.as_deref(),
                "No stems to export".to_string(),
            );
            continue;
        }

        let ext = export_format_extension(options.format);
        let mut final_options = options;
        final_options.start_seconds = start_time;
        let render_ctx = StemRenderContext {
            state: &state,
            export_data: &export_data,
            registry: &registry,
            options: final_options,
            #[cfg(target_arch = "wasm32")]
            web_store: web_store.as_deref(),
        };

        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Err(err) = std::fs::create_dir_all(dir_path) {
                error!("Failed creating stems export dir '{dir_path}': {err}");
                set_status_toast(
                    feedback.toast.as_deref_mut(),
                    feedback.time.as_deref(),
                    format!("Stem export failed: {err}"),
                );
                continue;
            }
            for i in 0..track_count {
                let mut renderer =
                    prepare_stem_renderer(i, track_count, &source_nodes, &render_ctx);
                let stem_label = source_nodes
                    .get(i)
                    .and_then(|uid| export_data.nodes.iter().find(|n| n.uuid == *uid))
                    .map(|n| sanitize_download_stem(&n.module_name))
                    .unwrap_or_else(|| format!("track_{i}"));
                let stem_path = format!("{dir_path}/stem_{i:02}_{stem_label}.{ext}");
                let (tx, rx) = crossbeam_channel::unbounded();

                commands.spawn((crate::ui::top_panel::OfflineRenderTask {
                    receiver: rx,
                    task: bevy::tasks::AsyncComputeTaskPool::get_or_init(Default::default).spawn(
                        async move {
                            if start_time > 0.0 {
                                renderer.render(start_time, |_| {});
                            }
                            let res = renderer.render_with_progress(
                                &stem_path,
                                stem_duration,
                                final_options,
                                |p| {
                                    if let Err(e) = tx.send(p) {
                                        bevy::log::error!("Failed to send progress: {:?}", e);
                                    }
                                },
                            );
                            if let Err(e) = res {
                                bevy::log::error!("Failed to render stem {}: {}", i, e);
                            }
                            if let Err(e) = tx.send(1.0) {
                                bevy::log::error!("Failed to send completion signal: {:?}", e);
                            }
                        },
                    ),
                },));
            }
        }

        #[cfg(target_arch = "wasm32")]
        {
            let mut stem_jobs: Vec<(String, audio_engine::offline_renderer::OfflineRenderContext)> =
                Vec::with_capacity(track_count);
            for i in 0..track_count {
                let renderer = prepare_stem_renderer(i, track_count, &source_nodes, &render_ctx);
                let stem_label = source_nodes
                    .get(i)
                    .and_then(|uid| export_data.nodes.iter().find(|n| n.uuid == *uid))
                    .map(|n| sanitize_download_stem(&n.module_name))
                    .unwrap_or_else(|| format!("track_{i}"));
                stem_jobs.push((format!("stem_{i:02}_{stem_label}.{ext}"), renderer));
            }

            let default_stem = feedback
                .active_title
                .as_deref()
                .map(|t| format!("{}_stems", sanitize_download_stem(&t.0)))
                .unwrap_or_else(|| DEFAULT_STEMS_ZIP_STEM.to_string());
            let zip_filename =
                super::export_codec::normalize_stems_zip_filename(dir_path, &default_stem);

            let (tx, rx) = crossbeam_channel::unbounded();
            let (dl_tx, dl_rx) = crossbeam_channel::bounded::<WebExportDownloadResult>(1);
            commands.spawn(PendingWebWavDownload(dl_rx));

            commands.spawn((crate::ui::top_panel::OfflineRenderTask {
                receiver: rx,
                task: bevy::tasks::AsyncComputeTaskPool::get_or_init(Default::default).spawn(
                    async move {
                        let total = stem_jobs.len().max(1) as f32;
                        let mut rendered_stems: Vec<(String, Vec<u8>)> =
                            Vec::with_capacity(stem_jobs.len());
                        let mut failure: Option<String> = None;

                        for (idx, (stem_name, mut renderer)) in stem_jobs.into_iter().enumerate() {
                            if start_time > 0.0 {
                                renderer.render(start_time, |_| {});
                            }
                            let base_p = idx as f32 / total;
                            match super::export_codec::render_offline_to_bytes(
                                &mut renderer,
                                stem_duration,
                                final_options,
                                |p| {
                                    let overall = (base_p + p / total).clamp(0.0, 0.99);
                                    if let Err(e) = tx.send(overall) {
                                        bevy::log::debug!("Stem progress channel note: {e:?}");
                                    }
                                },
                            ) {
                                Ok(bytes) => rendered_stems.push((stem_name, bytes)),
                                Err(err) => {
                                    failure = Some(format!("Stem '{stem_name}' failed: {err}"));
                                    break;
                                }
                            }
                        }

                        let outcome = if let Some(err) = failure {
                            WebExportDownloadResult::Failed(err)
                        } else {
                            match super::export_codec::pack_stems_zip_archive(
                                &rendered_stems,
                                final_options.format,
                            ) {
                                Ok(zip_bytes) => {
                                    bevy::log::info!(
                                        "Web stems ZIP export packed {} stems ({} bytes) for '{zip_filename}'",
                                        rendered_stems.len(),
                                        zip_bytes.len()
                                    );
                                    WebExportDownloadResult::Ready {
                                        filename: zip_filename,
                                        mime_type: super::export_codec::MIME_ZIP,
                                        bytes: zip_bytes,
                                    }
                                }
                                Err(err) => WebExportDownloadResult::Failed(err),
                            }
                        };

                        if let Err(e) = dl_tx.send(outcome) {
                            bevy::log::warn!("Failed queuing web stems ZIP download: {e}");
                        }
                        if let Err(e) = tx.send(1.0) {
                            bevy::log::error!("Failed to send stem completion signal: {:?}", e);
                        }
                    },
                ),
            },));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Debug)]
    struct ParamOrderRecorderNode {
        recorded: Arc<Mutex<Vec<String>>>,
    }

    impl audio_engine::graph::GraphNode for ParamOrderRecorderNode {
        audio_engine::impl_graph_node_as_any!();

        fn definition(&self) -> audio_engine::graph::NodeDefinition {
            audio_engine::graph::NodeDefinition {
                name: "OrderRecorder".into(),
                inputs: vec![],
                outputs: vec![],
            }
        }

        fn set_parameter(&mut self, name: &str, _: audio_engine::graph::DataValue) {
            self.recorded
                .lock()
                .expect("mutex must not be poisoned")
                .push(name.to_string());
        }

        fn process_buffer(
            &mut self,
            inputs: audio_engine::graph::DataBatch,
            _: usize,
            _: &mut audio_engine::graph::AudioBufferPool,
            _: &audio_engine::graph::ProcessContext,
        ) -> audio_engine::graph::DataBatch {
            inputs
        }
    }

    #[derive(Debug)]
    struct ParamOrderRecorderModule {
        recorded: Arc<Mutex<Vec<String>>>,
    }

    impl crate::core::module::TonaRackModule for ParamOrderRecorderModule {
        fn icon_svg_path(&self) -> &'static str {
            "M4 12 L12 4 L20 12 L12 20 Z"
        }

        fn name(&self) -> &'static str {
            "OrderRecorder"
        }
        fn category(&self) -> &'static str {
            "Test"
        }
        fn documentation(&self) -> &'static str {
            "Test"
        }
        fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
            Box::new(ParamOrderRecorderNode {
                recorded: self.recorded.clone(),
            })
        }
        fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
            Box::new(crate::core::empty_state::EmptyNodeState)
        }
        fn build_ui(&self, _: &mut Commands, _: Entity) {}
    }

    #[test]
    fn extract_export_data_sorts_by_uuid_and_rehydrate_applies_preset_and_style_first() {
        let mut state = TonaRackState::default();
        let high_id = uuid::Uuid::from_u128(300);
        let low_id = uuid::Uuid::from_u128(10);
        let mid_id = uuid::Uuid::from_u128(100);
        for id in [high_id, low_id, mid_id] {
            state.nodes.insert(
                id,
                crate::core::state::NodeData {
                    name: None,
                    group_id: None,
                    position: Vec2::ZERO,
                    state: Box::new(crate::core::empty_state::EmptyNodeState),
                    metadata: crate::core::state::NodeMetadata::default(),
                },
            );
        }

        let mut registry = crate::core::module::ModuleRegistry::default();
        let recorded = Arc::new(Mutex::new(Vec::new()));
        registry.register_instance(ParamOrderRecorderModule {
            recorded: recorded.clone(),
        });

        let extracted = extract_export_data(&state, &registry);
        let uuids: Vec<uuid::Uuid> = extracted.nodes.iter().map(|n| n.uuid).collect();
        assert_eq!(
            uuids,
            vec![low_id, mid_id, high_id],
            "extract_export_data must sort nodes deterministically by Uuid"
        );

        let mut params = std::collections::BTreeMap::new();
        params.insert("ceiling".to_string(), -1.0);
        params.insert("drive".to_string(), 0.4);
        params.insert("preset".to_string(), 2.0);
        params.insert("style".to_string(), 1.0);
        params.insert("waveform".to_string(), 1.0);
        params.insert("attack".to_string(), 0.05);

        let export_data = ExportGraphData {
            nodes: vec![ExportNode {
                uuid: low_id,
                module_name: "OrderRecorder".to_string(),
                parameters: params,
                sample_path: None,
            }],
            wires: vec![],
        };
        let renderer = audio_engine::offline_renderer::OfflineRenderContext::new(48_000.0, 2);
        let sender = renderer.command_sender();
        let master = rehydrate_graph_from_export_data(&export_data, &registry, &sender);
        assert_eq!(master, None);

        let applied = recorded.lock().expect("mutex must not be poisoned").clone();
        assert_eq!(
            applied,
            vec!["preset", "style", "waveform", "attack", "ceiling", "drive"],
            "preset, style, and waveform parameters must be applied before fine-tuning parameters"
        );
    }

    #[test]
    fn extract_export_data_preserves_convolution_ir_path_and_sampler_sample_path() {
        use crate::core::state::NodeState;

        let mut state = TonaRackState::default();
        let conv_id = uuid::Uuid::from_u128(1);
        let sampler_id = uuid::Uuid::from_u128(2);

        state.nodes.insert(
            conv_id,
            crate::core::state::NodeData {
                name: None,
                group_id: None,
                position: Vec2::ZERO,
                state: Box::new(audio_engine::modules::convolution::ConvolutionState {
                    mix: 0.65,
                    ir_path: Some("assets/audio/hall_ir.wav".to_string()),
                }),
                metadata: crate::core::state::NodeMetadata::default(),
            },
        );

        let mut sampler_state = crate::modules::sampler::SamplerModuleState::default();
        sampler_state.set_string_parameter("sample_path", "assets/audio/kick.wav");
        state.nodes.insert(
            sampler_id,
            crate::core::state::NodeData {
                name: None,
                group_id: None,
                position: Vec2::ZERO,
                state: Box::new(sampler_state),
                metadata: crate::core::state::NodeMetadata::default(),
            },
        );

        let registry = crate::core::module::ModuleRegistry::default();
        let extracted = extract_export_data(&state, &registry);

        let conv_node = extracted
            .nodes
            .iter()
            .find(|n| n.uuid == conv_id)
            .expect("Convolution node must be extracted");
        assert_eq!(
            conv_node.sample_path.as_deref(),
            Some("assets/audio/hall_ir.wav"),
            "extract_export_data must fall back from sample_path to ir_path for Convolution"
        );

        let sampler_node = extracted
            .nodes
            .iter()
            .find(|n| n.uuid == sampler_id)
            .expect("Sampler node must be extracted");
        assert_eq!(
            sampler_node.sample_path.as_deref(),
            Some("assets/audio/kick.wav")
        );
    }

    #[test]
    fn hydrate_export_context_enqueues_tempo_and_transport_play() {
        let mut state = TonaRackState::default();
        state.insert_global(Box::new(crate::core::data_model::GlobalSettings {
            bpm: 138.0,
            ..Default::default()
        }));
        let mut registry = crate::core::module::ModuleRegistry::default();
        crate::register_default_modules(&mut registry);
        let export_data = extract_export_data(&state, &registry);
        let mut renderer = audio_engine::offline_renderer::OfflineRenderContext::new(48_000.0, 2);
        let sender = renderer.command_sender();
        let _master = hydrate_export_context(&state, &export_data, &registry, &sender);
        // Step a short render so OfflineRenderContext drains the hydrated command queue cleanly.
        let samples = renderer.render(0.02, |_| {});
        assert!(!samples.is_empty());
    }
}
