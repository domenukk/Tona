use audio_engine::{
    graph::GraphNode,
    modules::neural_amp::{
        NAM_DEFAULT_FALLBACK_SAMPLE_RATE, NamLoadedMessage, NeuralAmpNode, NeuralAmpState,
        PARAM_MODEL_PATH,
    },
};
use bevy::{ecs::relationship::Relationship, prelude::*};
use vut::{Button, Interaction};

use crate::{core::module::TonaRackModule, ui::widgets::file_selector::LoadFileRequest};

const NEURAL_AMP_MODULE_NAME: &str = "NeuralAmp";
const NEURAL_AMP_MODULE_CATEGORY: &str = "Distortion";
const NAM_FILE_EXTENSION: &str = "nam";
const LOAD_BUTTON_LABEL: &str = "Load .nam";
const MAX_ANCESTOR_WALK: usize = 10;
const DEFAULT_HOST_BLOCK_FRAMES: usize = 256;

/// Amp head cabinet silhouette with twin control knobs (`0 0 24 24`).
const ICON_SVG_PATH: &str = "M3 6 H21 V18 H3 Z M6 10 H18 V15 H6 Z M7.5 8 A0.8 0.8 0 1 0 9.1 8 A0.8 0.8 0 1 0 7.5 8 M11.2 8 A0.8 0.8 0 1 0 12.8 8 A0.8 0.8 0 1 0 11.2 8 M14.9 8 A0.8 0.8 0 1 0 16.5 8 A0.8 0.8 0 1 0 14.9 8";

/// Marker component attached to the `"Load .nam"` file-picker button on a `NeuralAmp` card.
#[derive(Component, Debug, Default)]
struct NeuralAmpLoadButton;

/// Bevy message requesting off-RT `.nam` capture loading for `node_id`.
#[derive(Event, Debug, Clone)]
pub struct LoadNamModelFromPath {
    /// Target audio graph node identifier.
    pub node_id: crate::audio::graph::NodeId,
    /// Native disk path or `mem://<uuid>` web file reference.
    pub path: String,
}

impl Message for LoadNamModelFromPath {}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Component)]
struct LoadNamModelTask {
    task: bevy::tasks::Task<Result<std::sync::Arc<NamLoadedMessage>, String>>,
}

/// Bevy module wrapper for [`NeuralAmpNode`] with native async & Web `mem://` `.nam` loading.
#[derive(Debug, Default)]
pub struct NeuralAmpModule;

impl TonaRackModule for NeuralAmpModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        NEURAL_AMP_MODULE_NAME
    }

    fn category(&self) -> &'static str {
        NEURAL_AMP_MODULE_CATEGORY
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(NeuralAmpState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<NeuralAmpState>(
            NEURAL_AMP_MODULE_NAME,
            raw_json,
        )
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(NeuralAmpNode::default())
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        for param in node.parameters() {
            if let Some(val) = node_data.state.get_parameter(&param.name) {
                node.set_parameter(&param.name, val);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(state) = node_data.state.as_any().downcast_ref::<NeuralAmpState>()
            && let Some(path) = state.model_path.as_deref()
            && !path.is_empty()
        {
            node.set_string_parameter(PARAM_MODEL_PATH, path);
        }
    }

    fn hydrate_node(
        &self,
        commands: &mut Commands,
        entity: Entity,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(state) = node_data.state.as_any().downcast_ref::<NeuralAmpState>()
            && let Some(path) = state.model_path.as_deref()
            && !path.is_empty()
        {
            let path_clone = path.to_string();
            commands.queue(move |world: &mut World| {
                let Some(&node_id) = world.get::<crate::audio::graph::NodeId>(entity) else {
                    return;
                };
                if world.contains_resource::<bevy::ecs::message::Messages<LoadNamModelFromPath>>() {
                    world.write_message(LoadNamModelFromPath {
                        node_id,
                        path: path_clone,
                    });
                }
            });
        }
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(NeuralAmpNode::NODE_DOC, NEURAL_AMP_MODULE_NAME)
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
        commands.entity(parent).with_children(|root| {
            root.spawn((
                Button,
                NeuralAmpLoadButton,
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(26.0),
                    margin: UiRect::top(Val::Px(6.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border_radius: BorderRadius::all(Val::Px(4.0)),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.18, 0.21, 0.27)),
            ))
            .with_children(|btn| {
                btn.spawn((
                    Text::new(LOAD_BUTTON_LABEL),
                    TextFont {
                        font_size: FontSize::Px(11.5),
                        ..default()
                    },
                    TextColor(Color::srgb(0.95, 0.94, 0.90)),
                ));
            });
        });
    }

    fn plugin(&self, app: &mut App) {
        app.add_message::<LoadNamModelFromPath>();
        app.add_systems(Update, handle_nam_load_button);
        #[cfg(not(target_arch = "wasm32"))]
        app.add_systems(
            Update,
            (load_nam_model_native_system, poll_load_nam_model_system),
        );
        #[cfg(target_arch = "wasm32")]
        app.add_systems(Update, load_nam_model_web_system);
    }
}

type NamLoadButtonQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Interaction),
    (Changed<Interaction>, With<NeuralAmpLoadButton>),
>;

fn handle_nam_load_button(
    mut load_requests: MessageWriter<LoadFileRequest>,
    query: NamLoadButtonQuery,
    node_query: Query<&crate::audio::graph::NodeId>,
    parent_query: Query<&ChildOf>,
) {
    for (entity, interaction) in &query {
        if *interaction != Interaction::Pressed {
            continue;
        }
        let mut current = entity;
        let mut target_node_entity = None;
        for _ in 0..MAX_ANCESTOR_WALK {
            if node_query.get(current).is_ok() {
                target_node_entity = Some(current);
                break;
            }
            if let Ok(parent) = parent_query.get(current) {
                current = parent.get();
            } else {
                break;
            }
        }
        if let Some(requester) = target_node_entity {
            load_requests.write(LoadFileRequest {
                requester,
                param_name: Some(PARAM_MODEL_PATH.to_string()),
                initial_directory: None,
                extensions: vec![NAM_FILE_EXTENSION.to_string()],
            });
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn load_nam_model_native_system(
    mut commands: Commands,
    mut events: MessageReader<LoadNamModelFromPath>,
    q_nodes: Query<(Entity, &crate::audio::graph::NodeId)>,
    backend: Option<Res<crate::audio::backend::AudioBackend>>,
) {
    let host_sr = backend
        .as_ref()
        .map_or(NAM_DEFAULT_FALLBACK_SAMPLE_RATE, |b| {
            let sr = f64::from(b.live_sample_rate_hz());
            if sr.is_finite() && sr > 0.0 {
                sr
            } else {
                NAM_DEFAULT_FALLBACK_SAMPLE_RATE
            }
        });

    for event in events.read() {
        let Some((entity, _)) = q_nodes.iter().find(|(_, nid)| **nid == event.node_id) else {
            warn!("NeuralAmp: entity not found for node {:?}", event.node_id);
            continue;
        };
        let raw_path = event.path.clone();
        let pool = bevy::tasks::AsyncComputeTaskPool::get();
        let task = pool.spawn(async move {
            let trimmed = raw_path.trim();
            let (display_path, json_str) = if trimmed.starts_with('{') {
                (None, trimmed.to_string())
            } else {
                let text = std::fs::read_to_string(std::path::Path::new(trimmed))
                    .map_err(|err| format!("failed to read '{trimmed}': {err}"))?;
                (Some(trimmed.to_string()), text)
            };
            NamLoadedMessage::compile_from_json(
                display_path,
                &json_str,
                host_sr,
                DEFAULT_HOST_BLOCK_FRAMES,
            )
            .map_err(|err| err.to_string())
        });
        commands.entity(entity).insert(LoadNamModelTask { task });
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn poll_load_nam_model_system(
    mut commands: Commands,
    backend: Res<crate::audio::backend::AudioBackend>,
    mut q_tasks: Query<(Entity, &crate::audio::graph::NodeId, &mut LoadNamModelTask)>,
) {
    for (entity, node_id, mut task) in &mut q_tasks {
        if let Some(res) =
            bevy::tasks::block_on(bevy::tasks::futures_lite::future::poll_once(&mut task.task))
        {
            commands.entity(entity).remove::<LoadNamModelTask>();
            match res {
                Ok(msg) => {
                    if let Err(err) = backend.command_sender.try_send(
                        crate::audio::backend::AudioCommand::SendNodeMessage(
                            (*node_id).into(),
                            audio_engine::graph::GraphMessage::Custom(msg),
                        ),
                    ) {
                        error!(
                            "NeuralAmp: failed sending NamLoadedMessage to {node_id:?}: {err:?}"
                        );
                    }
                }
                Err(err) => {
                    error!("NeuralAmp: failed loading model for {node_id:?}: {err}");
                }
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn load_nam_model_web_system(
    mut events: MessageReader<LoadNamModelFromPath>,
    web_store: Option<Res<crate::ui::file_dialog_web::WebFileStore>>,
    backend: Res<crate::audio::backend::AudioBackend>,
) {
    const MEM_PREFIX: &str = "mem://";
    let sr = f64::from(backend.live_sample_rate_hz());
    let host_sr = if sr.is_finite() && sr > 0.0 {
        sr
    } else {
        NAM_DEFAULT_FALLBACK_SAMPLE_RATE
    };
    for event in events.read() {
        let trimmed = event.path.trim();
        let json_opt = if trimmed.starts_with('{') {
            Some(trimmed.to_string())
        } else if let Some(uuid) = trimmed.strip_prefix(MEM_PREFIX) {
            web_store
                .as_ref()
                .and_then(|store| store.files.get(uuid))
                .and_then(|bytes| match std::str::from_utf8(bytes) {
                    Ok(s) => Some(s.to_string()),
                    Err(err) => {
                        error!("NeuralAmp: invalid UTF-8 in uploaded .nam '{trimmed}': {err}");
                        None
                    }
                })
        } else {
            None
        };
        let Some(json_str) = json_opt else {
            warn!("NeuralAmp (web): .nam payload not found in WebFileStore for '{trimmed}'");
            continue;
        };
        match NamLoadedMessage::compile_from_json(
            Some(trimmed.to_string()),
            &json_str,
            host_sr,
            DEFAULT_HOST_BLOCK_FRAMES,
        ) {
            Ok(msg) => {
                if let Err(err) = backend.command_sender.try_send(
                    crate::audio::backend::AudioCommand::SendNodeMessage(
                        event.node_id.into(),
                        audio_engine::graph::GraphMessage::Custom(msg),
                    ),
                ) {
                    error!("NeuralAmp (web): failed sending NamLoadedMessage: {err:?}");
                }
            }
            Err(err) => {
                error!("NeuralAmp (web): failed parsing '{trimmed}': {err}");
            }
        }
    }
}
