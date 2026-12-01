pub use audio_engine::modules::wasm_dsp::{
    WasmCompiledMessage, WasmDspNode, WasmDspState as EngineState,
};
use bevy::{
    ecs::{message::Message, relationship::Relationship},
    prelude::*,
};
use serde::{Deserialize, Serialize};
use vut::{Button, Interaction};

use crate::{
    core::{module::TonaRackModule, state::NodeState},
    ui::{auto_builder::build_automatic_ui, theme::Theme, widgets::file_selector::LoadFileRequest},
};

const WASM_LOAD_PAD_X_PX: f32 = 10.0;
const WASM_LOAD_PAD_Y_PX: f32 = 5.0;
const WASM_LOAD_MARGIN_TOP_PX: f32 = 5.0;
const WASM_LOAD_BORDER_PX: f32 = 1.0;
const WASM_LOAD_RADIUS_PX: f32 = 3.5;
const WASM_LOAD_FONT_SIZE_PX: f32 = 10.5;

/// `WasmDspModule` struct.
#[derive(Debug, Default)]
pub struct WasmDspModule;

const ICON_SVG_PATH: &str =
    "M12 3 L20 7.5 V16.5 L12 21 L4 16.5 V7.5 Z M7.5 10 L9.5 15 L12 11 L14.5 15 L16.5 10";

impl TonaRackModule for WasmDspModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "WasmDsp"
    }

    fn category(&self) -> &'static str {
        "Utility"
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::GraphNode> {
        Box::new(WasmDspNode::default())
    }

    fn default_state(&self) -> Box<dyn NodeState> {
        Box::new(WasmDspModuleState::default())
    }

    fn deserialize_state_json(&self, raw_json: &str) -> Result<Box<dyn NodeState>, String> {
        crate::core::state_serde::deserialize_wrapped_or_engine_node_state(
            self.name(),
            raw_json,
            |engine_state: EngineState| WasmDspModuleState {
                wasm_path: engine_state.wasm_path.clone(),
                engine_state,
            },
        )
    }

    fn hydrate_node(
        &self,
        commands: &mut Commands,
        entity: Entity,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(state) = node_data
            .state
            .as_any()
            .downcast_ref::<WasmDspModuleState>()
            && let Some(path) = &state.wasm_path
        {
            let path_clone = path.clone();
            commands.queue(move |world: &mut World| {
                if let Some(node_id) = world.get::<crate::audio::graph::NodeId>(entity) {
                    world.write_message(LoadWasmFromPath {
                        node_id: *node_id,
                        path: path_clone,
                    });
                }
            });
        }
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        let default_node = WasmDspNode::default();
        build_automatic_ui(commands, parent, &default_node);

        // Tactile keycap "Load WASM" button on the aluminum faceplate
        commands.entity(parent).with_children(|p| {
            p.spawn((
                Button,
                Node {
                    padding: UiRect::axes(Val::Px(WASM_LOAD_PAD_X_PX), Val::Px(WASM_LOAD_PAD_Y_PX)),
                    margin: UiRect::top(Val::Px(WASM_LOAD_MARGIN_TOP_PX)),
                    border: UiRect::all(Val::Px(WASM_LOAD_BORDER_PX)),
                    border_radius: BorderRadius::all(Val::Px(WASM_LOAD_RADIUS_PX)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BorderColor::from(Theme::CHASSIS_BORDER),
                BackgroundColor(Theme::CHASSIS_KEYCAP),
                WasmLoadButton,
                Transform::default(),
                GlobalTransform::default(),
            ))
            .with_children(|btn| {
                btn.spawn((
                    Text::new("Load WASM"),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(WASM_LOAD_FONT_SIZE_PX),
                        ..default()
                    },
                    TextColor(Theme::INK_PRIMARY),
                ));
            });
        });
    }

    fn documentation(&self) -> &'static str {
        "A fully featured WASM DSP node that allows loading custom DSP algorithms compiled to WebAssembly."
    }

    fn plugin(&self, app: &mut App) {
        app.add_message::<LoadWasmFromPath>()
            .add_message::<LoadFileRequest>();

        #[cfg(not(target_arch = "wasm32"))]
        app.add_systems(Update, (load_wasm_system, poll_load_wasm_system));

        app.add_systems(Update, handle_wasm_load_button);
    }
}

#[derive(Component)]
struct WasmLoadButton;

/// `WasmDspModuleState` struct.
#[expect(
    clippy::unsafe_derive_deserialize,
    reason = "state is plain serializable data (no unsafe fields or invariants); derived Deserialize cannot construct an invalid value"
)]
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WasmDspModuleState {
    /// The `wasm_path`.
    pub wasm_path: Option<String>,
    /// The `engine_state`.
    pub engine_state: EngineState,
}

serde_anymap::impl_serdeany!(WasmDspModuleState);

#[cfg_attr(feature = "std", typetag::serde)]
impl NodeState for WasmDspModuleState {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn clone_box(&self) -> Box<dyn NodeState> {
        Box::new(self.clone())
    }
    fn module_name(&self) -> &'static str {
        "WasmDsp"
    }
    fn as_raw(&self) -> *const std::ffi::c_void {
        core::ptr::from_ref::<Self>(self).cast::<std::ffi::c_void>()
    }
    fn as_raw_mut(&mut self) -> *mut std::ffi::c_void {
        core::ptr::from_mut::<Self>(self).cast::<std::ffi::c_void>()
    }

    fn parameter_index(&self, name: &str) -> Option<u32> {
        self.engine_state.parameter_index(name)
    }

    fn set_parameter(&mut self, name: &str, value: audio_engine::graph::DataValue) {
        self.engine_state.set_parameter(name, value);
    }

    fn get_parameter(&self, name: &str) -> Option<audio_engine::graph::DataValue> {
        self.engine_state.get_parameter(name)
    }

    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        self.engine_state.set_parameter_fast(idx, value);
    }

    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        self.engine_state.get_parameter_fast(idx)
    }

    fn set_string_parameter(&mut self, name: &str, value: &str) {
        if name == "wasm_path" {
            self.wasm_path = Some(value.to_string());
        }
        self.engine_state.set_string_parameter(name, value);
    }

    fn get_string_parameter(&self, name: &str) -> Option<String> {
        if name == "wasm_path" {
            self.wasm_path
                .clone()
                .or_else(|| self.engine_state.get_string_parameter(name))
        } else {
            self.engine_state.get_string_parameter(name)
        }
    }

    fn get_external_assets(&self) -> Vec<String> {
        if let Some(path) = &self.wasm_path {
            vec![path.clone()]
        } else {
            self.engine_state.get_external_assets()
        }
    }

    fn set_external_asset(&mut self, old_path: &str, new_path: &str) {
        if self.wasm_path.as_deref() == Some(old_path) {
            self.wasm_path = Some(new_path.to_string());
        }
        self.engine_state.set_external_asset(old_path, new_path);
    }
}

/// `LoadWasmFromPath` struct.
#[derive(Event, Debug, Clone)]
pub struct LoadWasmFromPath {
    /// The `node_id`.
    pub node_id: crate::audio::graph::NodeId,
    /// The `path`.
    pub path: String,
}
impl Message for LoadWasmFromPath {}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Component)]
struct LoadWasmTask {
    task: bevy::tasks::Task<Result<(wasmtime::Engine, wasmtime::Module), String>>,
}

#[cfg(not(target_arch = "wasm32"))]
fn load_wasm_system(
    mut commands: Commands,
    mut events: MessageReader<LoadWasmFromPath>,
    q_nodes: Query<(Entity, &crate::audio::graph::NodeId)>,
) {
    for event in events.read() {
        let path = event.path.clone();
        let target_node_id = event.node_id;

        let mut target_entity = None;
        for (entity, node_id) in &q_nodes {
            if *node_id == target_node_id {
                target_entity = Some(entity);
                break;
            }
        }

        let Some(entity) = target_entity else {
            warn!("Could not find entity for node_id {:?}", target_node_id);
            continue;
        };

        let thread_pool = bevy::tasks::AsyncComputeTaskPool::get();
        let path_for_task = path.clone();
        let task = thread_pool.spawn(async move {
            let engine = wasmtime::Engine::default();
            wasmtime::Module::from_file(&engine, std::path::Path::new(&path_for_task))
                .map(|module| (engine, module))
                .map_err(|e| e.to_string())
        });

        commands.entity(entity).insert(LoadWasmTask { task });
        info!("Spawned background task to load WASM: {}", path);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn poll_load_wasm_system(
    mut commands: Commands,
    backend: Res<crate::audio::backend::AudioBackend>,
    mut q_tasks: Query<(Entity, &crate::audio::graph::NodeId, &mut LoadWasmTask)>,
) {
    for (entity, node_id, mut task) in &mut q_tasks {
        if let Some(res) =
            bevy::tasks::block_on(bevy::tasks::futures_lite::future::poll_once(&mut task.task))
        {
            commands.entity(entity).remove::<LoadWasmTask>();
            match res {
                Ok((engine, module)) => {
                    info!("Successfully loaded WASM for node {:?}", node_id);
                    let msg = WasmCompiledMessage { engine, module };
                    if let Err(e) = backend.command_sender.try_send(
                        crate::audio::backend::AudioCommand::SendNodeMessage(
                            (*node_id).into(),
                            audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(msg)),
                        ),
                    ) {
                        error!("Failed to send WasmCompiledMessage: {:?}", e);
                    }
                }
                Err(e) => {
                    error!("Failed to load WASM for node {:?}: {}", node_id, e);
                }
            }
        }
    }
}

type WasmLoadButtonQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static Interaction), (Changed<Interaction>, With<WasmLoadButton>)>;

fn handle_wasm_load_button(
    mut load_requests: MessageWriter<LoadFileRequest>,
    query: WasmLoadButtonQuery,
    node_query: Query<&crate::audio::graph::NodeId>,
    parent_query: Query<&ChildOf>,
) {
    for (entity, interaction) in &query {
        if *interaction == Interaction::Pressed {
            let mut current_entity = entity;
            let mut node_entity = None;
            for _ in 0..10 {
                if node_query.get(current_entity).is_ok() {
                    node_entity = Some(current_entity);
                    break;
                }
                if let Ok(parent) = parent_query.get(current_entity) {
                    current_entity = parent.get();
                } else {
                    break;
                }
            }
            if let Some(requester) = node_entity {
                load_requests.write(LoadFileRequest {
                    requester,
                    param_name: Some("wasm_path".to_string()),
                    initial_directory: None,
                    extensions: vec!["wasm".into()],
                });
            }
        }
    }
}
