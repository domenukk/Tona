use bevy::prelude::*;

use super::{
    export::{extract_export_data, rehydrate_graph_from_export_data},
    save::update_state_from_world,
};
use crate::{
    audio::graph::NodeId,
    core::state::TonaRackState,
    ui::{editor::GraphEditorWorld, physics::NodePhysics, widgets::cables_3d::Cable3d},
};

#[derive(Component, Debug)]
pub struct FreezeTrackTask {
    pub timeline_entity: Entity,
    pub track_index: usize,
    pub file_path: String,
    pub duration_beats: f64,
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct FreezeTrackParams<'w, 's> {
    pub commands: Commands<'w, 's>,
    pub state: ResMut<'w, TonaRackState>,
    pub registry: Res<'w, crate::core::module::ModuleRegistry>,
    pub q_timeline: Query<
        'w,
        's,
        &'static mut vut_audio::widgets::arrangement_timeline::types::ArrangementTimelineState,
    >,
    pub backend: Option<Res<'w, crate::audio::backend::AudioBackend>>,
    pub transport: Option<Res<'w, crate::audio::music::Transport>>,
    pub node_query: Query<'w, 's, (&'static NodeId, &'static NodePhysics)>,
    pub wire_query: Query<'w, 's, &'static Cable3d>,
    pub world_query: Query<'w, 's, &'static Transform, With<GraphEditorWorld>>,
}

impl std::fmt::Debug for FreezeTrackParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FreezeTrackParams").finish_non_exhaustive()
    }
}

const FREEZE_SAMPLE_RATE: f64 = 44100.0;
const FREEZE_CHANNELS: usize = 2;
const DEFAULT_FREEZE_BEATS: f64 = 120.0;

pub fn freeze_track_handler(
    trigger: On<vut_audio::widgets::arrangement_timeline::events::FreezeTrack>,
    mut params: FreezeTrackParams,
) {
    let event = trigger.event();
    let track_idx = event.track_index;
    let timeline_entity = event.target;

    if try_unfreeze_track(&mut params, timeline_entity, track_idx) {
        return;
    }

    info!("Freezing track {}", track_idx);

    let duration_beats = match params.q_timeline.get(timeline_entity) {
        Ok(tl) => tl
            .clips
            .iter()
            .filter(|c| c.track_index == track_idx)
            .map(|c| c.start_beat + c.duration_beats)
            .reduce(f64::max)
            .filter(|&b| b > 0.0)
            .unwrap_or(DEFAULT_FREEZE_BEATS),
        Err(err) => {
            bevy::log::debug!(
                "Timeline entity {timeline_entity:?} missing timeline state ({err}); using default freeze duration"
            );
            DEFAULT_FREEZE_BEATS
        }
    };

    let bpm = params
        .transport
        .as_ref()
        .map_or(120.0, |t| f64::from(t.bpm))
        .max(1.0);
    let duration_seconds = duration_beats * 60.0 / bpm;

    update_state_from_world(
        &mut params.state,
        &params.node_query,
        &params.wire_query,
        &params.world_query,
    );

    let renderer = audio_engine::offline_renderer::OfflineRenderContext::new(
        FREEZE_SAMPLE_RATE,
        FREEZE_CHANNELS,
    );
    let sender = renderer.command_sender();

    let export_data = extract_export_data(&params.state, &params.registry);
    let master_node = rehydrate_graph_from_export_data(&export_data, &params.registry, &sender);
    if let Err(e) = sender.send(crate::audio::backend::AudioCommand::SetMasterOutput(
        master_node.map(Into::into),
    )) {
        error!(
            "Failed to send SetMasterOutput command for track freeze: {:?}",
            e
        );
    }

    mute_other_tracks(&params, &export_data, &sender, track_idx);

    let frozen_path = format!("samples/frozen_track_{track_idx}.wav");
    spawn_freeze_render_task(
        &mut params.commands,
        renderer,
        &frozen_path,
        timeline_entity,
        track_idx,
        duration_beats,
        duration_seconds,
    );
}

fn try_unfreeze_track(
    params: &mut FreezeTrackParams,
    timeline_entity: Entity,
    track_idx: usize,
) -> bool {
    if let Ok(mut timeline_state) = params.q_timeline.get_mut(timeline_entity)
        && timeline_state.tracks[track_idx].is_frozen
    {
        timeline_state.tracks[track_idx].is_frozen = false;
        let frozen_path = format!("samples/frozen_track_{track_idx}.wav");
        timeline_state.clips.retain(|c| c.file_path != frozen_path);

        info!("Unfreezing track {}", track_idx);
        if let Some(backend) = &params.backend
            && let Err(e) = backend.command_sender.try_send(
                crate::audio::backend::AudioCommand::SetTrackFrozen {
                    track_id: track_idx,
                    is_frozen: false,
                },
            )
        {
            error!("Failed to send SetTrackFrozen command: {:?}", e);
        }
        return true;
    }
    false
}

fn mute_other_tracks(
    params: &FreezeTrackParams,
    export_data: &super::export::ExportGraphData,
    sender: &audio_engine::offline_renderer::OfflineCommandSender,
    track_idx: usize,
) {
    let sequencer_state = params
        .state
        .get_global::<crate::core::data_model::SequencerState>();
    let track_count = sequencer_state.map_or(16, |s| s.sequencer_data.tracks.len());
    let source_nodes: Vec<uuid::Uuid> = export_data
        .nodes
        .iter()
        .filter(|n| n.module_name != "Output")
        .map(|n| n.uuid)
        .collect();

    for j in 0..track_count {
        if j != track_idx {
            let fallback_id = uuid::Uuid::from_u128(j as u128);
            let other_track_node_id = if export_data.nodes.iter().any(|n| n.uuid == fallback_id) {
                NodeId(fallback_id)
            } else {
                NodeId(source_nodes.get(j).copied().unwrap_or(fallback_id))
            };
            if let Err(e) = sender.send(crate::audio::backend::AudioCommand::SetGain(
                other_track_node_id.into(),
                0.0,
            )) {
                error!("Failed to send SetGain command: {:?}", e);
            }
        }
    }
}

fn spawn_freeze_render_task(
    commands: &mut Commands,
    mut renderer: audio_engine::offline_renderer::OfflineRenderContext,
    frozen_path: &str,
    timeline_entity: Entity,
    track_idx: usize,
    duration_beats: f64,
    duration_seconds: f64,
) {
    let (tx, rx) = crossbeam_channel::unbounded();
    let options = audio_engine::io::ExportOptions {
        format: audio_engine::io::ExportFormat::Wav,
        bit_depth: audio_engine::io::BitDepth::Float32,
        dither_type: audio_engine::io::DitherType::None,
        tail_length_seconds: 0.0,
        start_seconds: 0.0,
        sample_rate: None,
    };

    let path_clone = frozen_path.to_string();
    let file_path = frozen_path.to_string();

    commands.spawn((
        crate::ui::top_panel::OfflineRenderTask {
            receiver: rx,
            task: bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                if let Some(parent) = std::path::Path::new(&path_clone).parent()
                    && !parent.as_os_str().is_empty()
                    && let Err(e) = std::fs::create_dir_all(parent)
                {
                    bevy::log::error!("Failed to create frozen sample dir {parent:?}: {e}");
                }
                let res =
                    renderer.render_with_progress(&path_clone, duration_seconds, options, |p| {
                        if let Err(e) = tx.send(p) {
                            bevy::log::error!("Failed to send progress: {:?}", e);
                        }
                    });
                if let Err(e) = res {
                    bevy::log::error!("Failed to render frozen track: {}", e);
                }
                if let Err(e) = tx.send(1.0) {
                    bevy::log::error!("Failed to send completion signal: {:?}", e);
                }
            }),
        },
        FreezeTrackTask {
            timeline_entity,
            track_index: track_idx,
            file_path,
            duration_beats,
        },
    ));
}

pub fn handle_freeze_track_completion_system(
    mut commands: Commands,
    mut q_tasks: Query<(
        Entity,
        &crate::ui::top_panel::OfflineRenderTask,
        &FreezeTrackTask,
    )>,
    mut q_timeline: Query<
        &mut vut_audio::widgets::arrangement_timeline::types::ArrangementTimelineState,
    >,
    backend: Option<Res<crate::audio::backend::AudioBackend>>,
) {
    for (entity, task, freeze_task) in &mut q_tasks {
        if task.task.is_finished() {
            if let Ok(mut state) = q_timeline.get_mut(freeze_task.timeline_entity) {
                state.tracks[freeze_task.track_index].is_frozen = true;

                let new_clip = vut_audio::widgets::arrangement_timeline::types::TimelineClip {
                    track_index: freeze_task.track_index,
                    lane_index: 0,
                    start_beat: 0.0,
                    duration_beats: freeze_task.duration_beats,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    name: format!("{} (Frozen)", state.tracks[freeze_task.track_index].name),
                    color: state.tracks[freeze_task.track_index].color,
                    file_path: freeze_task.file_path.clone(),
                    is_reversed: false,
                    warp_markers: vec![],
                    stretch_algorithm:
                        vut_audio::widgets::arrangement_timeline::types::TimeStretchAlgorithm::default(),
                    pitch_curve: None,
                };
                state.clips.push(new_clip);

                info!("Successfully frozen track {}", freeze_task.track_index);

                if let Some(backend) = &backend {
                    let cache = match crate::audio::decoder::decode_audio_file(
                        std::path::Path::new(&freeze_task.file_path),
                    ) {
                        Ok(decoded) => Some(std::sync::Arc::new(decoded.samples)),
                        Err(err) => {
                            bevy::log::error!(
                                "Failed to decode frozen cache from {}: {err}",
                                freeze_task.file_path
                            );
                            None
                        }
                    };

                    if let Err(e) = backend.command_sender.try_send(
                        crate::audio::backend::AudioCommand::SetTrackFrozenCache {
                            track_id: freeze_task.track_index,
                            cache,
                        },
                    ) {
                        error!("Failed to send SetTrackFrozenCache command: {:?}", e);
                    }

                    if let Err(e) = backend.command_sender.try_send(
                        crate::audio::backend::AudioCommand::SetTrackFrozen {
                            track_id: freeze_task.track_index,
                            is_frozen: true,
                        },
                    ) {
                        error!("Failed to send SetTrackFrozen command: {:?}", e);
                    }
                }
            }
            commands.entity(entity).try_despawn();
        }
    }
}
