use std::collections::HashSet;

use bevy::prelude::*;

use crate::{
    audio::{
        decoder::{DecodedAudio, decode_audio_file},
        graph::{NodeId as BevyNodeId, PendingProcessor},
        music::EngineNodeCpuUsage,
    },
    modules::audio_clip::AudioClipNode,
};

pub const DEFAULT_FREEZE_THRESHOLD_US: u64 = 500;
pub const DEFAULT_FREEZE_DURATION_SECONDS: f64 = 10.0;
pub const DEFAULT_FREEZE_BEATS: f64 = 20.0;
pub const NODE_FREEZE_SAMPLE_RATE: f64 = 44100.0;
pub const NODE_FREEZE_CHANNELS: usize = 2;

#[derive(Resource, Debug)]
pub struct SmartFreezeSettings {
    pub enabled: bool,
    pub threshold_us: u64,
}

impl Default for SmartFreezeSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_us: DEFAULT_FREEZE_THRESHOLD_US,
        }
    }
}

#[derive(Resource, Default, Debug)]
pub struct NodeActivityTracker {
    pub last_edit: std::collections::HashMap<audio_engine::graph::NodeId, f64>,
}

#[derive(Resource, Default, Debug)]
pub struct FrozenNodes(pub HashSet<audio_engine::graph::NodeId>);

#[derive(Component, Debug)]
pub struct FrozenTask {
    pub target_node: audio_engine::graph::NodeId,
}

#[derive(Debug)]
pub struct SmartFreezePlugin;

impl Plugin for SmartFreezePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SmartFreezeSettings>()
            .init_resource::<FrozenNodes>()
            .init_resource::<NodeActivityTracker>()
            .add_systems(Update, track_node_activity)
            .add_systems(Update, monitor_cpu_usage)
            .add_systems(Update, handle_freeze_completion_system);
    }
}

fn track_node_activity(
    mut events: bevy::ecs::message::MessageReader<crate::core::events::AppEvent>,
    mut tracker: ResMut<NodeActivityTracker>,
    time: Res<Time>,
) {
    for event in events.read() {
        if let crate::core::events::AppEvent::ParameterChange { node_id, .. } = event {
            tracker.last_edit.insert(
                audio_engine::graph::NodeId(*node_id),
                time.elapsed_secs_f64(),
            );
        }
        if let crate::core::events::AppEvent::ParameterStringChange { node_id, .. } = event {
            tracker.last_edit.insert(
                audio_engine::graph::NodeId(*node_id),
                time.elapsed_secs_f64(),
            );
        }
        if let crate::core::events::AppEvent::NodeMoved { node_id, .. } = event {
            tracker.last_edit.insert(
                audio_engine::graph::NodeId(*node_id),
                time.elapsed_secs_f64(),
            );
        }
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct MonitorCpuUsageParams<'w, 's> {
    commands: Commands<'w, 's>,
    asset_server: Option<Res<'w, AssetServer>>,
    settings: Res<'w, SmartFreezeSettings>,
    cpu_usage: Res<'w, EngineNodeCpuUsage>,
    state: Res<'w, crate::core::state::TonaRackState>,
    frozen_nodes: ResMut<'w, FrozenNodes>,
    tracker: Res<'w, NodeActivityTracker>,
    time: Res<'w, Time>,
    existing_toasts: Query<'w, 's, Entity, With<vut::portal::ToastTimer>>,
}

/// Toast positioning constants.
const TOAST_TOP_OFFSET: f32 = 56.0;
const TOAST_RIGHT_OFFSET: f32 = 24.0;
const TOAST_PADDING_H: f32 = 16.0;
const TOAST_PADDING_V: f32 = 10.0;
const TOAST_BORDER_RADIUS: f32 = 6.0;
const TOAST_DURATION_SECS: f32 = 5.0;
const TOAST_BG_ALPHA: f32 = 0.94;
const TOAST_FONT_SIZE: f32 = 13.0;

/// Spawns a freeze suggestion toast notification for an idle, CPU-heavy node.
fn spawn_freeze_suggestion_toast(
    commands: &mut Commands,
    asset_server: Option<&AssetServer>,
    message: String,
) {
    let anchor = commands
        .spawn((
            Node::default(),
            Transform::default(),
            GlobalTransform::default(),
            bevy::camera::visibility::RenderLayers::layer(1),
            Name::new("ToastAnchor"),
        ))
        .id();

    let text_font = match asset_server {
        Some(server) => TextFont {
            font: bevy::text::FontSource::from(server.load(crate::ui::theme::Theme::font_main())),
            font_size: bevy::text::FontSize::Px(TOAST_FONT_SIZE),
            ..Default::default()
        },
        None => TextFont {
            font_size: bevy::text::FontSize::Px(TOAST_FONT_SIZE),
            ..Default::default()
        },
    };

    commands
        .spawn((
            vut::portal::PortalContent {
                anchor_entity: anchor,
            },
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(TOAST_TOP_OFFSET),
                right: Val::Px(TOAST_RIGHT_OFFSET),
                padding: UiRect::axes(Val::Px(TOAST_PADDING_H), Val::Px(TOAST_PADDING_V)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(TOAST_BORDER_RADIUS)),
                ..Default::default()
            },
            BorderColor::from(crate::ui::theme::Theme::BORDER_NODE),
            BackgroundColor(Color::srgba(0.12, 0.12, 0.14, TOAST_BG_ALPHA)),
            ZIndex(5000),
            Transform::default(),
            GlobalTransform::default(),
            bevy::camera::visibility::RenderLayers::layer(1),
            vut::portal::ToastTimer {
                timer: Timer::from_seconds(TOAST_DURATION_SECS, TimerMode::Once),
            },
            Name::new("ToastPortal"),
        ))
        .with_children(|toast| {
            toast.spawn((
                Text::new(message),
                text_font,
                TextColor(crate::ui::theme::Theme::TEXT_PRIMARY),
                bevy::camera::visibility::RenderLayers::layer(1),
            ));
        });
}

fn monitor_cpu_usage(params: MonitorCpuUsageParams) {
    let mut commands = params.commands;
    let asset_server = params.asset_server;
    let settings = params.settings;
    let cpu_usage = params.cpu_usage;
    let state = params.state;
    let mut frozen_nodes = params.frozen_nodes;
    let tracker = params.tracker;
    let time = params.time;
    let existing_toasts = params.existing_toasts;
    if !settings.enabled {
        return;
    }

    let current_time = time.elapsed_secs_f64();

    for (node_id, duration) in &cpu_usage.0 {
        if frozen_nodes.0.contains(node_id) || *duration <= settings.threshold_us {
            continue;
        }

        let last_edit = tracker.last_edit.get(node_id).copied().unwrap_or(0.0);
        if current_time - last_edit <= DEFAULT_FREEZE_DURATION_SECONDS {
            continue;
        }

        let node_uuid = node_id.0;
        if let Some(node_data) = state.nodes.get(&node_uuid) {
            info!(
                "Suggesting freeze for idle heavy node: {}",
                node_data.state.module_name()
            );
            frozen_nodes.0.insert(*node_id);
            for toast_entity in &existing_toasts {
                commands.entity(toast_entity).try_despawn();
            }
            let message = format!(
                "{} idle - freeze to save CPU?",
                node_data.state.module_name()
            );
            spawn_freeze_suggestion_toast(&mut commands, asset_server.as_deref(), message);
            break;
        }
    }
}

/// Spawns an offline render task to freeze `target_node`, setting `SetMasterOutput`
/// and converting `duration_beats` into seconds using `bpm`.
pub fn spawn_node_freeze_render_task(
    commands: &mut Commands,
    state: &crate::core::state::TonaRackState,
    registry: &crate::core::module::ModuleRegistry,
    target_node: audio_engine::graph::NodeId,
    duration_beats: f64,
    bpm: f32,
) {
    let mut renderer = audio_engine::offline_renderer::OfflineRenderContext::new(
        NODE_FREEZE_SAMPLE_RATE,
        NODE_FREEZE_CHANNELS,
    );
    let sender = renderer.command_sender();
    let export_data = crate::audio::persistence::export::extract_export_data(state, registry);
    let master_node = crate::audio::persistence::export::rehydrate_graph_from_export_data(
        &export_data,
        registry,
        &sender,
    );
    let target_or_master = if export_data.nodes.iter().any(|n| n.uuid == target_node.0) {
        Some(target_node)
    } else {
        master_node.map(Into::into)
    };
    if let Err(e) = sender.send(crate::audio::backend::AudioCommand::SetMasterOutput(
        target_or_master,
    )) {
        error!(
            "Failed to send SetMasterOutput command for node freeze: {:?}",
            e
        );
    }

    let safe_bpm = f64::from(bpm).max(1.0);
    let duration_seconds = duration_beats.max(1.0) * 60.0 / safe_bpm;
    let path = format!("samples/frozen_{}.wav", target_node.0);
    let (tx, rx) = crossbeam_channel::unbounded();
    let options = audio_engine::io::ExportOptions {
        format: audio_engine::io::ExportFormat::Wav,
        bit_depth: audio_engine::io::BitDepth::Float32,
        dither_type: audio_engine::io::DitherType::None,
        tail_length_seconds: 0.0,
        start_seconds: 0.0,
        sample_rate: None,
    };

    commands.spawn((
        crate::ui::top_panel::OfflineRenderTask {
            receiver: rx,
            task: bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                let res =
                    renderer.render_with_progress(&path, duration_seconds, options, |progress| {
                        if let Err(e) = tx.send(progress) {
                            bevy::log::error!("Failed to send freeze progress: {:?}", e);
                        }
                    });
                if let Err(e) = res {
                    bevy::log::error!("Failed to render frozen node audio: {}", e);
                }
                if let Err(e) = tx.send(1.0) {
                    bevy::log::error!("Failed to send freeze completion signal: {:?}", e);
                }
            }),
        },
        FrozenTask { target_node },
    ));
}

pub fn handle_freeze_completion_system(
    mut commands: Commands,
    mut q_tasks: Query<(
        Entity,
        &crate::ui::top_panel::OfflineRenderTask,
        &FrozenTask,
    )>,
    mut state: ResMut<crate::core::state::TonaRackState>,
    q_nodes: Query<(Entity, &BevyNodeId, &crate::ui::physics::NodePhysics)>,
    registry: Res<crate::core::module::ModuleRegistry>,
    q_children: Query<&Children>,
    backend: Option<Res<crate::audio::backend::AudioBackend>>,
) {
    for (entity, task, freeze_task) in &mut q_tasks {
        if !task.task.is_finished() {
            continue;
        }

        info!(
            "Freeze task finished for node {:?}",
            freeze_task.target_node
        );

        let path = format!("samples/frozen_{}.wav", freeze_task.target_node.0);
        match decode_audio_file(std::path::Path::new(&path)) {
            Ok(decoded) => {
                replace_node_with_audio_clip(
                    &mut commands,
                    &mut state,
                    &q_nodes,
                    &registry,
                    &q_children,
                    backend.as_deref(),
                    FreezeReplacement {
                        freeze_task,
                        decoded,
                    },
                );
            }
            Err(e) => {
                error!("Failed to decode frozen audio file: {:?}", e);
            }
        }

        commands.entity(entity).try_despawn();
    }
}

struct FreezeReplacement<'a> {
    freeze_task: &'a FrozenTask,
    decoded: DecodedAudio,
}

fn replace_node_with_audio_clip(
    commands: &mut Commands,
    state: &mut crate::core::state::TonaRackState,
    q_nodes: &Query<(Entity, &BevyNodeId, &crate::ui::physics::NodePhysics)>,
    registry: &crate::core::module::ModuleRegistry,
    q_children: &Query<&Children>,
    backend: Option<&crate::audio::backend::AudioBackend>,
    replacement: FreezeReplacement<'_>,
) {
    let freeze_task = replacement.freeze_task;
    let decoded = replacement.decoded;
    let Some((old_entity, old_pos)) = find_node_position(q_nodes, freeze_task.target_node.0) else {
        return;
    };

    let audio_clip_node = AudioClipNode {
        sample_data: Some(std::sync::Arc::new(decoded.samples)),
        channels: decoded.channels as usize,
        sample_rate: decoded.sample_rate as f32,
        ..Default::default()
    };

    let new_node_id = BevyNodeId::default();

    if let Some(module) = registry.get("AudioClip") {
        state.nodes.insert(
            new_node_id.0,
            crate::core::state::NodeData {
                state: module.default_state(),
                position: old_pos,
                metadata: crate::core::state::NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );
    }

    let mut had_outgoing_wire = false;
    for wire in &mut state.wires {
        if wire.source_node == freeze_task.target_node.0 {
            wire.source_node = new_node_id.0;
            had_outgoing_wire = true;
        }
        if wire.dest_node == freeze_task.target_node.0 {
            wire.dest_node = new_node_id.0;
        }
    }

    if !had_outgoing_wire
        && let Some(backend) = backend
        && let Err(e) =
            backend
                .command_sender
                .try_send(crate::audio::backend::AudioCommand::SetMasterOutput(Some(
                    new_node_id.into(),
                )))
    {
        error!(
            "Failed to send SetMasterOutput for replaced frozen node: {:?}",
            e
        );
    }

    commands.spawn((
        BevyNodeId(new_node_id.0),
        crate::audio::graph::AudioNode,
        PendingProcessor(Box::new(audio_clip_node)),
        crate::ui::physics::NodePhysics {
            target_position: old_pos,
            current_position: old_pos,
            ..Default::default()
        },
        crate::core::module::ModuleTypeComponent("AudioClip".to_string()),
    ));

    crate::ui::library::commands_despawn_recursive(old_entity, commands, q_children);
    state.nodes.remove(&freeze_task.target_node.0);

    info!(
        "Replaced node {:?} with new AudioClip node {:?}",
        freeze_task.target_node, new_node_id
    );
}

fn find_node_position(
    q_nodes: &Query<(Entity, &BevyNodeId, &crate::ui::physics::NodePhysics)>,
    target_uuid: uuid::Uuid,
) -> Option<(Entity, Vec2)> {
    for (e, id, phys) in q_nodes {
        if id.0 == target_uuid {
            return Some((e, phys.target_position));
        }
    }
    None
}
