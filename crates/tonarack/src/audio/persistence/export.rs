use bevy::prelude::*;

use super::{
    events::{ExportEvent, ExportStemsEvent},
    save::update_state_from_world_with_graph,
};
use crate::{
    audio::graph::NodeId,
    core::state::TonaRackState,
    ui::{editor::GraphEditorWorld, physics::NodePhysics, widgets::cables_3d::Cable3d},
};

const DEFAULT_EXPORT_DURATION_SECS: f64 = 10.0;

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
            sample_path: node_data.state.get_string_parameter("sample_path"),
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

/// Completed offline WAV bounce awaiting main-thread browser Blob download on `wasm32`.
#[cfg(target_arch = "wasm32")]
#[derive(Component, Debug)]
pub struct PendingWebWavDownload(pub crossbeam_channel::Receiver<(String, Vec<u8>)>);

/// Polls completed `wasm32` offline WAV exports and triggers browser `.wav` downloads.
#[cfg(target_arch = "wasm32")]
pub fn poll_web_wav_downloads_system(
    mut commands: Commands,
    q: Query<(Entity, &PendingWebWavDownload)>,
) {
    for (ent, pending) in &q {
        match pending.0.try_recv() {
            Ok((filename, wav_bytes)) => {
                crate::ui::file_dialog_web::trigger_web_binary_download(
                    &filename,
                    "audio/wav",
                    &wav_bytes,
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
        let mut renderer =
            audio_engine::offline_renderer::OfflineRenderContext::new(export_sample_rate, 2);
        let sender = renderer.command_sender();

        info!("Rehydrating graph for export...");
        let export_data = extract_export_data(&state, &registry);
        let master_node = rehydrate_graph_from_export_data_with_state(
            &export_data,
            Some(&state),
            &registry,
            &sender,
        );
        #[cfg(target_arch = "wasm32")]
        if let Some(store) = web_store.as_deref() {
            hydrate_wasm_export_samples(&export_data, store, &sender);
        }

        let export_bpm = state
            .get_global::<crate::core::data_model::GlobalSettings>()
            .map_or(120.0, |g| g.bpm);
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
                    audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                        seq_state.clone(),
                    )),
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
                    audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                        synth_state.clone(),
                    )),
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
                    audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                        ps_state.clone(),
                    )),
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

        let (tx, rx) = crossbeam_channel::unbounded();
        let path_clone = path.clone();
        #[cfg(target_arch = "wasm32")]
        let (wav_tx, wav_rx) = crossbeam_channel::bounded::<(String, Vec<u8>)>(1);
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
                        let total_secs = (duration + final_options.tail_length_seconds).max(0.1);
                        let pcm = renderer.render(total_secs, |p| {
                            if let Err(e) = tx.send(p) {
                                bevy::log::debug!("Export progress channel note: {e:?}");
                            }
                        });
                        let (bytes, sha) = audio_engine::engine::input_capture::encode_wav_bytes(
                            &pcm,
                            2,
                            export_sample_rate.round().max(8_000.0) as u32,
                            audio_engine::engine::input_capture::WavEncodingFormat::Pcm16,
                        );
                        let filename = if path_clone.trim().is_empty() {
                            "tona_export.wav".to_string()
                        } else {
                            path_clone
                        };
                        bevy::log::info!(
                            "Web WAV export encoded {} bytes (sha256={sha}) for '{filename}'",
                            bytes.len()
                        );
                        if let Err(e) = wav_tx.send((filename, bytes)) {
                            bevy::log::warn!("Failed queuing web WAV download: {e}");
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

pub fn export_stems_system(
    mut commands: Commands,
    mut events: MessageReader<ExportStemsEvent>,
    mut state: ResMut<TonaRackState>,
    world_queries: ExportWorldQueries,
    registry: Res<crate::core::module::ModuleRegistry>,
) {
    for event in events.read() {
        let dir_path = &event.dir_path;
        let options = event.options;
        let stem_duration = event
            .range
            .as_ref()
            .map_or(DEFAULT_EXPORT_DURATION_SECS, |r| (r.end - r.start).max(0.0));
        info!(
            "Exporting stems to directory: {} (duration: {}s)",
            dir_path, stem_duration
        );

        update_state_from_world_with_graph(
            &mut state,
            &world_queries.node_query,
            &world_queries.wire_query,
            &world_queries.world_query,
            world_queries.audio_graph.as_deref(),
        );

        let sequencer_state = state.get_global::<crate::core::data_model::SequencerState>();
        let track_count = sequencer_state.map_or(16, |s| s.sequencer_data.tracks.len());

        let export_data = extract_export_data(&state, &registry);
        let source_nodes: Vec<uuid::Uuid> = export_data
            .nodes
            .iter()
            .filter(|n| n.module_name != "Output")
            .map(|n| n.uuid)
            .collect();

        for i in 0..track_count {
            let fallback_id = uuid::Uuid::from_u128(i as u128);
            let track_node_id = if export_data.nodes.iter().any(|n| n.uuid == fallback_id) {
                NodeId(fallback_id)
            } else {
                NodeId(source_nodes.get(i).copied().unwrap_or(fallback_id))
            };

            let stem_sample_rate = options.sample_rate.map_or_else(
                || f64::from(audio_engine::constants::DEFAULT_SAMPLE_RATE),
                f64::from,
            );
            let mut renderer =
                audio_engine::offline_renderer::OfflineRenderContext::new(stem_sample_rate, 2);
            let sender = renderer.command_sender();
            let master_node = rehydrate_graph_from_export_data(&export_data, &registry, &sender);

            if let Err(e) = sender.send(crate::audio::backend::AudioCommand::SetMasterOutput(
                master_node.map(Into::into),
            )) {
                error!(
                    "Failed to send SetMasterOutput command for stem export: {:?}",
                    e
                );
            }

            let track_volume = sequencer_state
                .and_then(|s| s.sequencer_data.tracks.get(i).map(|t| t.volume))
                .unwrap_or(1.0);
            if let Err(e) = sender.send(crate::audio::backend::AudioCommand::SetGain(
                track_node_id.into(),
                track_volume,
            )) {
                error!("Failed to send SetGain command for stem track: {:?}", e);
            }

            for j in 0..track_count {
                if j != i {
                    let other_fallback = uuid::Uuid::from_u128(j as u128);
                    let other_track_node_id =
                        if export_data.nodes.iter().any(|n| n.uuid == other_fallback) {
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

            let stem_path = format!("{dir_path}/stem_{i}.wav");
            let (tx, rx) = crossbeam_channel::unbounded();

            commands.spawn((crate::ui::top_panel::OfflineRenderTask {
                receiver: rx,
                task: bevy::tasks::AsyncComputeTaskPool::get_or_init(Default::default).spawn(
                    async move {
                        let res = renderer.render_with_progress(
                            &stem_path,
                            stem_duration,
                            options,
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
}
