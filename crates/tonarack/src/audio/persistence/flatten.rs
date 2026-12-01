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
pub struct FlattenTask {
    pub timeline_entity: Entity,
    pub track_index: usize,
    pub start_beat: f64,
    pub duration_beats: f64,
    pub file_path: String,
    pub color: bevy::prelude::Color,
}

pub type FlattenQueries<'w, 's> = (
    Query<'w, 's, (&'static NodeId, &'static NodePhysics)>,
    Query<'w, 's, &'static Cable3d>,
    Query<'w, 's, &'static Transform, With<GraphEditorWorld>>,
    Query<
        'w,
        's,
        &'static vut_audio::widgets::arrangement_timeline::types::ArrangementTimelineState,
    >,
    Option<Res<'w, crate::audio::music::Transport>>,
);

const FLATTEN_SAMPLE_RATE: f64 = 44100.0;
const FLATTEN_CHANNELS: usize = 2;

pub fn flatten_comp_handler(
    trigger: On<vut_audio::widgets::arrangement_timeline::events::FlattenComp>,
    mut commands: Commands,
    mut state: ResMut<TonaRackState>,
    registry: Res<crate::core::module::ModuleRegistry>,
    queries: FlattenQueries,
) {
    let (node_query, wire_query, world_query, q_timeline, transport) = queries;
    let event = trigger.event();
    let track_idx = event.track_index;
    let timeline_entity = event.target;

    info!("Observer handling FlattenComp for track {}", track_idx);

    let Ok(timeline_state) = q_timeline.get(timeline_entity) else {
        return;
    };

    let track_comping = &timeline_state.track_comping[track_idx];
    if track_comping.active_zones.is_empty() {
        warn!("No active zones to flatten for track {}", track_idx);
        return;
    }

    let (start, duration) = compute_comp_bounds(track_comping);
    let color = find_track_clip_color(timeline_state, track_idx);

    update_state_from_world(&mut state, &node_query, &wire_query, &world_query);

    let renderer = audio_engine::offline_renderer::OfflineRenderContext::new(
        FLATTEN_SAMPLE_RATE,
        FLATTEN_CHANNELS,
    );
    let sender = renderer.command_sender();

    let export_data = extract_export_data(&state, &registry);
    let master_node = rehydrate_graph_from_export_data(&export_data, &registry, &sender);
    if let Err(e) = sender.send(crate::audio::backend::AudioCommand::SetMasterOutput(
        master_node.map(Into::into),
    )) {
        error!(
            "Failed to send SetMasterOutput command for flatten: {:?}",
            e
        );
    }
    mute_other_tracks_for_flatten(&state, &export_data, &sender, track_idx);

    let bpm = transport.map_or(120.0, |t| f64::from(t.bpm)).max(1.0);
    let duration_seconds = duration * 60.0 / bpm;

    let flattened_path = format!("samples/flattened_track_{track_idx}.wav");
    spawn_flatten_render_task(
        &mut commands,
        renderer,
        FlattenRenderParams {
            flattened_path: &flattened_path,
            duration_beats: duration,
            duration_seconds,
            timeline_entity,
            track_idx,
            start_beat: start,
            color,
        },
    );
}

fn compute_comp_bounds(
    track_comping: &audio_engine::data_model::sequencer::TrackCompingState,
) -> (f64, f64) {
    let start = track_comping
        .active_zones
        .iter()
        .map(|z| z.start_beat)
        .fold(f64::INFINITY, f64::min);
    let end = track_comping
        .active_zones
        .iter()
        .map(|z| z.start_beat + z.length_beats)
        .fold(f64::NEG_INFINITY, f64::max);
    (start, end - start)
}

fn find_track_clip_color(
    timeline_state: &vut_audio::widgets::arrangement_timeline::types::ArrangementTimelineState,
    track_idx: usize,
) -> bevy::prelude::Color {
    timeline_state
        .clips
        .iter()
        .find(|c| c.track_index == track_idx)
        .map_or(bevy::prelude::Color::linear_rgb(0.0, 1.0, 0.0), |c| c.color)
}

fn mute_other_tracks_for_flatten(
    state: &TonaRackState,
    export_data: &super::export::ExportGraphData,
    sender: &audio_engine::offline_renderer::OfflineCommandSender,
    track_idx: usize,
) {
    let sequencer_state = state.get_global::<crate::core::data_model::SequencerState>();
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

/// Parameters for spawning a flatten render task.
struct FlattenRenderParams<'a> {
    flattened_path: &'a str,
    duration_beats: f64,
    duration_seconds: f64,
    timeline_entity: Entity,
    track_idx: usize,
    start_beat: f64,
    color: bevy::prelude::Color,
}

fn spawn_flatten_render_task(
    commands: &mut Commands,
    mut renderer: audio_engine::offline_renderer::OfflineRenderContext,
    params: FlattenRenderParams<'_>,
) {
    let FlattenRenderParams {
        flattened_path,
        duration_beats,
        duration_seconds,
        timeline_entity,
        track_idx,
        start_beat,
        color,
    } = params;
    let (tx, rx) = crossbeam_channel::unbounded();
    let options = audio_engine::io::ExportOptions {
        format: audio_engine::io::ExportFormat::Wav,
        bit_depth: audio_engine::io::BitDepth::Float32,
        dither_type: audio_engine::io::DitherType::None,
        tail_length_seconds: 0.0,
        start_seconds: 0.0,
        sample_rate: None,
    };

    let path_clone = flattened_path.to_string();
    let file_path = flattened_path.to_string();

    commands.spawn((
        crate::ui::top_panel::OfflineRenderTask {
            receiver: rx,
            task: bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                let res =
                    renderer.render_with_progress(&path_clone, duration_seconds, options, |p| {
                        if let Err(e) = tx.send(p) {
                            bevy::log::error!("Failed to send progress: {:?}", e);
                        }
                    });
                if let Err(e) = res {
                    bevy::log::error!("Failed to render flattened comp: {}", e);
                }
                if let Err(e) = tx.send(1.0) {
                    bevy::log::error!("Failed to send completion signal: {:?}", e);
                }
            }),
        },
        FlattenTask {
            timeline_entity,
            track_index: track_idx,
            start_beat,
            duration_beats,
            file_path,
            color,
        },
    ));
}

pub fn handle_flatten_completion_system(
    mut commands: Commands,
    mut q_tasks: Query<(
        Entity,
        &crate::ui::top_panel::OfflineRenderTask,
        &FlattenTask,
    )>,
    mut q_timeline: Query<
        &mut vut_audio::widgets::arrangement_timeline::types::ArrangementTimelineState,
    >,
) {
    for (entity, task, flatten_task) in &mut q_tasks {
        if task.task.is_finished() {
            if let Ok(mut state) = q_timeline.get_mut(flatten_task.timeline_entity) {
                let new_clip = vut_audio::widgets::arrangement_timeline::types::TimelineClip {
                    track_index: flatten_task.track_index,
                    lane_index: 0,
                    start_beat: flatten_task.start_beat,
                    duration_beats: flatten_task.duration_beats,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    name: format!(
                        "{} (Flattened)",
                        state.tracks[flatten_task.track_index].name
                    ),
                    color: flatten_task.color,
                    file_path: flatten_task.file_path.clone(),
                    is_reversed: false,
                    warp_markers: vec![],
                    stretch_algorithm:
                        vut_audio::widgets::arrangement_timeline::types::TimeStretchAlgorithm::default(),
                    pitch_curve: None,
                };

                state.clips.push(new_clip);

                let mut track_comping = state.track_comping[flatten_task.track_index].clone();
                track_comping.lanes.clear();
                track_comping.active_zones.clear();
                state.track_comping[flatten_task.track_index] = track_comping;

                info!(
                    "Successfully flattened comp and updated UI for track {}",
                    flatten_task.track_index
                );
            }
            commands.entity(entity).try_despawn();
        }
    }
}
