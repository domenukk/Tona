use bevy::prelude::*;
use tonarack::audio::backend::AudioBackend;
use vut::widgets::encoder::CreateAutomationBinding;

/// Stores all active automation curves sent to the audio engine so individual
/// bindings and pitch edits upsert curves without wiping prior automation.
#[derive(Resource, Default, Debug, Clone)]
pub struct ActiveAutomationCurves(pub Vec<audio_engine::data_model::arranger::AutomationCurve>);

impl ActiveAutomationCurves {
    /// Inserts a curve or replaces the existing entry with matching `(node_target, target_param)`.
    pub fn upsert(&mut self, curve: audio_engine::data_model::arranger::AutomationCurve) {
        if let Some(existing) = self.0.iter_mut().find(|existing| {
            existing.node_target == curve.node_target && existing.target_param == curve.target_param
        }) {
            *existing = curve;
        } else {
            self.0.push(curve);
        }
    }
}

fn upsert_and_send_automation_curve(
    curve: audio_engine::data_model::arranger::AutomationCurve,
    active_curves: Option<ResMut<ActiveAutomationCurves>>,
    commands: &mut Commands,
    backend: &AudioBackend,
) {
    let curves_to_send = if let Some(mut stored) = active_curves {
        stored.upsert(curve);
        stored.0.clone()
    } else {
        let initial = vec![curve.clone()];
        commands.queue(move |world: &mut World| {
            world
                .get_resource_or_insert_with(ActiveAutomationCurves::default)
                .upsert(curve);
        });
        initial
    };

    if let Err(e) =
        backend
            .command_sender
            .try_send(tonarack::audio::backend::AudioCommand::UpdateAutomation(
                curves_to_send,
            ))
    {
        error!("Failed to send automation update: {:?}", e);
    }
}

pub fn handle_create_automation_binding(
    trigger: On<CreateAutomationBinding>,
    backend: Res<AudioBackend>,
    encoder_q: Query<&vut::widgets::encoder::EncoderState>,
    active_curves: Option<ResMut<ActiveAutomationCurves>>,
    mut commands: Commands,
) {
    let event = trigger.event();
    info!(
        "Handling CreateAutomationBinding: track {} -> entity {:?}",
        event.track_index, event.target_entity
    );

    if let Ok(encoder_state) = encoder_q.get(event.target_entity)
        && let Some(state_key) = &encoder_state.state_key
    {
        info!("Target encoder state_key: {}", state_key);

        // Parse state_key: "Track{i}_{param}"
        if let Some(rest) = state_key.strip_prefix("Track")
            && let Some((idx_str, param_name)) = rest.split_once('_')
            && let Ok(target_track_idx) = idx_str.parse::<usize>()
        {
            info!(
                "Target track: {}, parameter: {}",
                target_track_idx, param_name
            );

            // Determine ParameterId
            let param_id = match param_name {
                "pan" => audio_engine::data_model::arranger::ParameterId::Standard(
                    audio_engine::data_model::arranger::StandardParameter::Pan,
                ),
                "vol" => audio_engine::data_model::arranger::ParameterId::Standard(
                    audio_engine::data_model::arranger::StandardParameter::Gain,
                ),
                _ => audio_engine::data_model::arranger::ParameterId::Custom(
                    param_name.to_string().into(),
                ),
            };

            // Create deterministic NodeId for the target track
            let target_node_id =
                audio_engine::graph::NodeId(uuid::Uuid::from_u128(target_track_idx as u128));

            // Create curve with initial point at current value
            let curve = audio_engine::data_model::arranger::AutomationCurve {
                node_target: target_node_id,
                target_param: param_id,
                lane: audio_engine::data_model::AutomationLane {
                    points: vec![audio_engine::data_model::automation::AutomationPoint {
                        position_beats: 0.0,
                        value: encoder_state.current,
                        curve: audio_engine::data_model::automation::CurveType::Linear,
                    }],
                    loop_start_idx: None,
                    loop_end_idx: None,
                },
            };

            upsert_and_send_automation_curve(curve, active_curves, &mut commands, &backend);
        }
    }
}

pub fn handle_update_pitch_automation(
    trigger: On<vut_audio::widgets::pitch_editor::UpdatePitchAutomationEvent>,
    backend: Res<tonarack::audio::backend::AudioBackend>,
    pitch_editor_q: Query<&vut_audio::widgets::pitch_editor::PitchEditorState>,
    mut timeline_q: Query<
        &mut vut_audio::widgets::arrangement_timeline::types::ArrangementTimelineState,
    >,
    active_curves: Option<ResMut<ActiveAutomationCurves>>,
    mut commands: Commands,
) {
    let event = trigger.event();
    info!(
        "Handling UpdatePitchAutomationEvent on entity {:?}",
        event.target
    );

    if let Ok(state) = pitch_editor_q.get(event.target)
        && let Some(node_target) = state.node_target
    {
        let mut points = Vec::new();
        for blob in &event.blobs {
            // Add point at start of blob
            points.push(audio_engine::data_model::automation::AutomationPoint {
                position_beats: blob.start_beat,
                value: blob.pitch_semitones,
                curve: audio_engine::data_model::automation::CurveType::Hold,
            });
            // Add point at end of blob to return to 0.0 (neutral shift)
            points.push(audio_engine::data_model::automation::AutomationPoint {
                position_beats: blob.start_beat + blob.duration_beats,
                value: 0.0,
                curve: audio_engine::data_model::automation::CurveType::Hold,
            });
        }

        // Sort points by position
        points.sort_by(|a, b| a.position_beats.total_cmp(&b.position_beats));

        let lane = audio_engine::data_model::AutomationLane {
            points,
            loop_start_idx: None,
            loop_end_idx: None,
        };

        let curve = audio_engine::data_model::arranger::AutomationCurve {
            node_target: audio_engine::graph::NodeId(node_target.0),
            target_param: audio_engine::data_model::arranger::ParameterId::Custom("pitch".into()),
            lane: lane.clone(),
        };

        upsert_and_send_automation_curve(curve, active_curves, &mut commands, &backend);

        // Persist to ArrangementTimelineState
        if let Some(clip_index) = state.clip_index
            && let Some(mut timeline_state) = timeline_q.iter_mut().next()
            && let Some(clip) = timeline_state.clips.get_mut(clip_index)
        {
            clip.pitch_curve = Some(audio_engine::data_model::arranger::PitchCurve { lane });
            info!("Persisted pitch curve to clip {}", clip_index);
        }
    }
}

pub fn handle_separate_stems(
    trigger: On<vut_audio::widgets::arrangement_timeline::events::SeparateStemsEvent>,
    backend: Res<tonarack::audio::backend::AudioBackend>,
    state: Query<&vut_audio::widgets::arrangement_timeline::types::ArrangementTimelineState>,
) {
    let event = trigger.event();
    if let Ok(timeline_state) = state.get(event.target)
        && let Some(clip) = timeline_state.clips.get(event.clip_index)
    {
        let target_node_id =
            audio_engine::graph::NodeId(uuid::Uuid::from_u128(clip.track_index as u128));

        // Hardcoded model path for now, matching common demucs placement or generic model name
        let model_path = "demucs.onnx".to_string();

        if let Err(e) =
            backend
                .command_sender
                .send(audio_engine::commands::AudioCommand::SeparateStems {
                    node_id: target_node_id,
                    model_path,
                })
        {
            error!("Failed to send SeparateStems command: {:?}", e);
        }
    }
}

#[derive(Resource, Debug)]
pub struct PreviewPlayerState {
    pub node_id: audio_engine::graph::NodeId,
    pub spawned: bool,
}

impl Default for PreviewPlayerState {
    fn default() -> Self {
        Self {
            node_id: audio_engine::graph::NodeId(uuid::Uuid::new_v4()),
            spawned: false,
        }
    }
}

pub fn ensure_preview_node_ready(
    mut state: ResMut<PreviewPlayerState>,
    backend: Option<Res<tonarack::audio::backend::AudioBackend>>,
    node_ids: Option<Res<audio_engine::data_model::DefaultVoiceNodeIds>>,
    mut audio_graph: ResMut<tonarack::audio::graph::AudioGraph>,
    mut tonarack_state: ResMut<tonarack::core::state::TonaRackState>,
    mut commands: Commands,
) {
    let Some(backend) = backend else {
        return;
    };
    let Some(node_ids) = node_ids else {
        return;
    };

    if !state.spawned {
        let node_id = state.node_id;

        // 1. Spawn SamplerNode in engine
        let mut sampler_node = Box::new(audio_engine::modules::sampler::SamplerNode::new(16));
        sampler_node.bpm_sync = 1.0;
        if let Err(e) =
            backend
                .command_sender
                .send(tonarack::audio::backend::AudioCommand::SpawnNode(
                    node_id,
                    sampler_node,
                ))
        {
            error!(
                "Failed to send SpawnNode command for preview player: {:?}",
                e
            );
        }

        // 2. Connect to output node
        if node_ids.output != audio_engine::graph::NodeId::default() {
            tonarack::ui::ui_actions::spawn_connection(
                &mut audio_graph,
                &mut tonarack_state,
                tonarack::audio::graph::NodeId(node_id.0),
                "out".to_string(),
                tonarack::audio::graph::NodeId(node_ids.output.0),
                "aux_in".to_string(),
            );
            info!(
                "Connected preview node {:?} to output {:?} (aux_in)",
                node_id, node_ids.output
            );
        }

        // Spawn minimal entity for preview node to satisfy load_sample_system in tona
        commands.spawn((
            tonarack::audio::graph::AudioNode,
            tonarack::audio::graph::NodeId(node_id.0),
            tonarack::modules::sampler::SamplerWaveformCache::default(),
        ));

        state.spawned = true;
        info!("Spawned preview node {:?}", node_id);
    }
}

pub fn handle_file_browser_file_clicked(
    trigger: On<vut_audio::widgets::file_browser::FileBrowserFileClicked>,
    state: Res<PreviewPlayerState>,
    mut load_events: MessageWriter<tonarack::modules::sampler::LoadSampleFromPath>,
) {
    let event = trigger.event();
    info!("Selected file for preview: {:?}", event.file_path);

    let path = std::path::Path::new(&event.file_path);
    if let Some(ext) = path.extension() {
        let ext_str = ext.to_string_lossy().to_lowercase();
        if ext_str == "wav" || ext_str == "mp3" || ext_str == "flac" {
            load_events.write(tonarack::modules::sampler::LoadSampleFromPath {
                node_id: tonarack::audio::graph::NodeId(state.node_id.0),
                path: event.file_path.clone(),
                trigger_preview: true,
            });
        }
    }
}

pub fn handle_export_request(
    trigger: On<vut_audio::widgets::export_dialog::ExportRequest>,
    mut export_events: MessageWriter<tonarack::audio::persistence::ExportEvent>,
    mut export_stems_events: MessageWriter<tonarack::audio::persistence::ExportStemsEvent>,
    _state: Res<tonarack::core::state::TonaRackState>,
) {
    let event = trigger.event();
    info!("Handling ExportRequest: {:?}", event);

    let format = match event.format.as_str() {
        "FLAC" => audio_engine::io::ExportFormat::Flac,
        "OGG" => audio_engine::io::ExportFormat::Ogg,
        "MP3" => audio_engine::io::ExportFormat::Mp3,
        _ => audio_engine::io::ExportFormat::Wav,
    };

    let dither_type = match event.dither.as_str() {
        "None" => audio_engine::io::DitherType::None,
        "NoiseShaping" => audio_engine::io::DitherType::NoiseShaping,
        _ => audio_engine::io::DitherType::Tpdf,
    };

    let bit_depth = match event.bit_depth.as_str() {
        "24-bit" => audio_engine::io::BitDepth::Pcm24,
        "32-bit" => audio_engine::io::BitDepth::Float32,
        _ => audio_engine::io::BitDepth::Pcm16,
    };

    let options = audio_engine::io::ExportOptions {
        format,
        bit_depth,
        dither_type,
        tail_length_seconds: f64::from(event.tail_length),
        start_seconds: 0.0,
        sample_rate: Some(event.sample_rate),
    };

    let range = if event.bounce_selection {
        // Hardcoded for now as we don't have easy access to loop range here without more context
        Some(0.0..10.0)
    } else {
        None
    };

    if event.stem_export {
        #[cfg(not(target_arch = "wasm32"))]
        let dir_path = if let Some(path) = rfd::FileDialog::new().pick_folder() {
            path.to_string_lossy().to_string()
        } else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        let dir_path = "tona_stems".to_string();

        export_stems_events.write(tonarack::audio::persistence::ExportStemsEvent {
            dir_path,
            options,
            range: None,
        });
    } else {
        #[cfg(not(target_arch = "wasm32"))]
        let path = if let Some(p) = rfd::FileDialog::new()
            .set_file_name(format!("tona_export.{}", event.format.to_lowercase()))
            .save_file()
        {
            p.to_string_lossy().to_string()
        } else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        let path = format!("tona_export.{}", event.format.to_lowercase());

        export_events.write(tonarack::audio::persistence::ExportEvent {
            path,
            options,
            range,
            spawn_cassette_parent: event.spawn_cassette_parent,
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn handle_instantiate_plugin(
    mut events: MessageReader<vut_audio::widgets::plugin_manager::InstantiatePluginEvent>,
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut tonarack_state: ResMut<tonarack::core::state::TonaRackState>,
    module_registry: Res<tonarack::core::module::ModuleRegistry>,
) {
    for event in events.read() {
        info!("Instantiating plugin: {}", event.path);

        let mut custom_state = tonarack::modules::clap_host::ClapHostState {
            plugin_path: Some(event.path.clone()),
            ..Default::default()
        };

        let path = std::path::Path::new(&event.path);
        let format = if let Some(ext) = path.extension() {
            if ext == "vst3" {
                tonarack::modules::clap_host::PluginFormat::VST3
            } else if ext == "component" || ext == "au" {
                tonarack::modules::clap_host::PluginFormat::AU
            } else {
                tonarack::modules::clap_host::PluginFormat::CLAP
            }
        } else {
            tonarack::modules::clap_host::PluginFormat::CLAP
        };
        custom_state.plugin_format = format;

        let module_name = match format {
            tonarack::modules::clap_host::PluginFormat::VST3 => "SandboxedVst3",
            tonarack::modules::clap_host::PluginFormat::AU => "AudioUnit",
            _ => "CLAP Host",
        };

        let new_id = audio_engine::graph::NodeId(uuid::Uuid::new_v4());

        tonarack::ui::ui_actions::spawn_node_dynamic(
            &mut commands,
            &asset_server,
            &module_registry,
            &mut tonarack_state,
            tonarack::ui::ui_actions::DynamicNodeParams {
                name: module_name,
                pos: Vec2::new(0.0, 0.0),
                options: tonarack::ui::ui_actions::SpawnNodeOptions {
                    id_override: Some(new_id.into()),
                    ..default()
                },
            },
        );

        if let Some(node_data) = tonarack_state.nodes.get_mut(&new_id.0) {
            node_data.state = Box::new(custom_state);
        }
    }
}

#[derive(Resource, Default, Debug)]
pub struct ClipDragMemory {
    pub start_event: Option<vut_audio::widgets::arrangement_timeline::events::ClipDragStart>,
}

#[derive(Debug)]
pub struct MoveClipUndoCommand {
    pub timeline_entity: Entity,
    pub track_index: usize,
    pub clip_index: usize,
    pub old_clip: vut_audio::widgets::arrangement_timeline::types::TimelineClip,
    pub new_clip: vut_audio::widgets::arrangement_timeline::types::TimelineClip,
}

impl tonarack::ui::undo::UndoCommand for MoveClipUndoCommand {
    fn execute(&mut self, world: &mut World) {
        let mut q_state = world
            .query::<&mut vut_audio::widgets::arrangement_timeline::types::ArrangementTimelineState>(
        );
        if let Ok(mut state) = q_state.get_mut(world, self.timeline_entity)
            && let Some(clip) = state.clips.get_mut(self.clip_index)
        {
            *clip = self.new_clip.clone();
        }
    }

    fn undo(&mut self, world: &mut World) {
        let mut q_state = world
            .query::<&mut vut_audio::widgets::arrangement_timeline::types::ArrangementTimelineState>(
        );
        if let Ok(mut state) = q_state.get_mut(world, self.timeline_entity)
            && let Some(clip) = state.clips.get_mut(self.clip_index)
        {
            *clip = self.old_clip.clone();
        }
    }

    fn description(&self) -> String {
        format!("Move Clip on Track {}", self.track_index)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

pub fn handle_clip_drag_start(
    trigger: On<vut_audio::widgets::arrangement_timeline::events::ClipDragStart>,
    mut memory: ResMut<ClipDragMemory>,
) {
    memory.start_event = Some(trigger.event().clone());
}

pub fn handle_clip_drag_end(
    trigger: On<vut_audio::widgets::arrangement_timeline::events::ClipDragEnd>,
    memory: Res<ClipDragMemory>,
    mut commands: Commands,
) {
    if let Some(start) = &memory.start_event {
        let end = trigger.event();
        if start.clip_index == end.clip_index && start.track_index == end.track_index {
            // Only push if it actually moved
            if start.old_clip.start_beat != end.new_clip.start_beat
                || start.old_clip.duration_beats != end.new_clip.duration_beats
            {
                let cmd = MoveClipUndoCommand {
                    timeline_entity: end.target,
                    track_index: end.track_index,
                    clip_index: end.clip_index,
                    old_clip: start.old_clip.clone(),
                    new_clip: end.new_clip.clone(),
                };
                commands.queue(move |world: &mut World| {
                    if world.contains_resource::<tonarack::ui::undo::UndoStack>() {
                        world.resource_scope(
                            |world, mut stack: Mut<tonarack::ui::undo::UndoStack>| {
                                stack.push(Box::new(cmd), world);
                            },
                        );
                    } else {
                        warn!(
                            "Skipping MoveClipUndoCommand: UndoStack resource is not initialized"
                        );
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use audio_engine::{
        data_model::arranger::{ParameterId, StandardParameter},
        queues::CommandReceiver,
    };
    use tonarack::audio::backend::AudioCommand;
    use uuid::Uuid;
    use vut::widgets::encoder::EncoderState;
    use vut_audio::widgets::{
        arrangement_timeline::{
            events::{ClipDragEnd, ClipDragStart},
            types::TimelineClip,
        },
        pitch_editor::{PitchBlob, PitchEditorState, UpdatePitchAutomationEvent},
    };

    use super::*;

    #[test]
    fn test_automation_curves_accumulate_and_upsert_across_handlers() {
        let mut app = App::new();
        let command_queue = audio_engine::queues::CommandQueue::new();
        let receiver = command_queue.clone();
        app.insert_resource(AudioBackend {
            command_sender: command_queue,
            ..Default::default()
        });
        app.init_resource::<ActiveAutomationCurves>();
        app.add_observer(handle_create_automation_binding);
        app.add_observer(handle_update_pitch_automation);

        let vol_encoder = app
            .world_mut()
            .spawn(EncoderState {
                min: 0.0,
                max: 1.0,
                current: 0.5,
                state_key: Some("Track0_vol".to_string()),
            })
            .id();
        let pan_encoder = app
            .world_mut()
            .spawn(EncoderState {
                min: -1.0,
                max: 1.0,
                current: -0.25,
                state_key: Some("Track1_pan".to_string()),
            })
            .id();
        let pitch_node = Uuid::new_v4();
        let pitch_editor = app
            .world_mut()
            .spawn(PitchEditorState {
                node_target: Some(audio_engine::NodeId(pitch_node)),
                ..Default::default()
            })
            .id();

        // 1. Bind Track 0 volume.
        app.world_mut().trigger(CreateAutomationBinding {
            track_index: 0,
            target_entity: vol_encoder,
            param_name: "vol".to_string(),
            amount: 1.0,
        });
        match receiver.try_receive() {
            Some(AudioCommand::UpdateAutomation(curves)) => {
                assert_eq!(curves.len(), 1);
                assert_eq!(
                    curves[0].target_param,
                    ParameterId::Standard(StandardParameter::Gain)
                );
            }
            other => panic!("Expected UpdateAutomation with 1 curve, got {other:?}"),
        }

        // 2. Bind Track 1 pan -> must accumulate alongside Track 0 gain (not wipe it).
        app.world_mut().trigger(CreateAutomationBinding {
            track_index: 1,
            target_entity: pan_encoder,
            param_name: "pan".to_string(),
            amount: 1.0,
        });
        match receiver.try_receive() {
            Some(AudioCommand::UpdateAutomation(curves)) => {
                assert_eq!(curves.len(), 2, "Second binding must preserve first curve");
                assert_eq!(
                    curves[0].target_param,
                    ParameterId::Standard(StandardParameter::Gain)
                );
                assert_eq!(
                    curves[1].target_param,
                    ParameterId::Standard(StandardParameter::Pan)
                );
            }
            other => panic!("Expected UpdateAutomation with 2 curves, got {other:?}"),
        }

        // 3. Edit pitch automation -> must accumulate alongside both encoder curves (3 total).
        app.world_mut().trigger(UpdatePitchAutomationEvent {
            target: pitch_editor,
            blobs: vec![PitchBlob {
                start_beat: 1.0,
                duration_beats: 2.0,
                pitch_semitones: 3.0,
            }],
        });
        match receiver.try_receive() {
            Some(AudioCommand::UpdateAutomation(curves)) => {
                assert_eq!(
                    curves.len(),
                    3,
                    "Pitch edit must merge with existing bindings"
                );
                assert_eq!(
                    curves[2].node_target,
                    audio_engine::graph::NodeId(pitch_node)
                );
                assert_eq!(curves[2].target_param, ParameterId::Custom("pitch".into()));
            }
            other => panic!("Expected UpdateAutomation with 3 curves, got {other:?}"),
        }

        // 4. Re-bind Track 0 volume with updated value -> must upsert in place (still 3 curves).
        app.world_mut()
            .get_mut::<EncoderState>(vol_encoder)
            .unwrap()
            .current = 0.9;
        app.world_mut().trigger(CreateAutomationBinding {
            track_index: 0,
            target_entity: vol_encoder,
            param_name: "vol".to_string(),
            amount: 1.0,
        });
        match receiver.try_receive() {
            Some(AudioCommand::UpdateAutomation(curves)) => {
                assert_eq!(
                    curves.len(),
                    3,
                    "Upsert must update existing curve in place"
                );
                assert!((curves[0].lane.points[0].value - 0.9).abs() < 1e-6);
            }
            other => panic!("Expected UpdateAutomation with 3 curves, got {other:?}"),
        }
    }

    #[test]
    fn test_handle_clip_drag_end_without_undo_stack_does_not_panic() {
        let mut app = App::new();
        app.init_resource::<ClipDragMemory>();
        app.add_observer(handle_clip_drag_start);
        app.add_observer(handle_clip_drag_end);

        let target = app.world_mut().spawn_empty().id();
        let old_clip = TimelineClip {
            track_index: 0,
            start_beat: 1.0,
            duration_beats: 2.0,
            ..Default::default()
        };
        let new_clip = TimelineClip {
            track_index: 0,
            start_beat: 3.0,
            duration_beats: 2.0,
            ..Default::default()
        };

        app.world_mut().trigger(ClipDragStart {
            target,
            track_index: 0,
            clip_index: 0,
            old_clip,
        });
        app.world_mut().trigger(ClipDragEnd {
            target,
            track_index: 0,
            clip_index: 0,
            new_clip,
        });
        app.update();
    }
}
