use bevy::prelude::*;

#[cfg(not(target_arch = "wasm32"))]
use super::loader::load_plugin_from_path;
use super::{
    audio_logic::ClapNode,
    components::{ClapHostModule, ClapHostState, ClapParamsUiContainer, PluginFormat},
    ui::{spawn_load_button, spawn_open_editor_button, spawn_preset_controls, spawn_status_label},
};
use crate::core::{module::TonaRackModule, state::NodeState};

const ICON_SVG_PATH: &str =
    "M6 7 H18 V17 H6 Z M9 7 V4 M15 7 V4 M9 17 V20 M15 17 V20 M10 12 L12 10 L14 12 L12 14 Z";

impl TonaRackModule for ClapHostModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "CLAP Host"
    }

    fn category(&self) -> &'static str {
        "External"
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        // Spawn an empty/unloaded node with default stereo audio_in / audio_out ports
        // so preset graphs can connect before a specific plugin binary is loaded.
        Box::new(
            ClapNode::new(
                None,
                None,
                vec![super::audio_logic::AudioPortConfig {
                    name: DEFAULT_AUDIO_IN_PORT.to_string(),
                    channels: DEFAULT_STEREO_CHANNELS,
                }],
                vec![super::audio_logic::AudioPortConfig {
                    name: DEFAULT_AUDIO_OUT_PORT.to_string(),
                    channels: DEFAULT_STEREO_CHANNELS,
                }],
                Entity::PLACEHOLDER,
                None,
                None,
            )
            .expect("Failed to create empty ClapNode"),
        )
    }

    fn spawn_audio_node_with_state(
        &self,
        node_data: Option<&crate::core::state::NodeData>,
    ) -> Box<dyn audio_engine::graph::GraphNode> {
        if let Some(data) = node_data {
            #[cfg(not(target_arch = "wasm32"))]
            {
                if let Some(path) = resolve_plugin_path(data)
                    && path.exists()
                {
                    bevy::log::debug!(
                        "CLAP Host attempting to load plugin from: {}",
                        path.display()
                    );
                    // NOLINT: load failure is logged by the error! below and falls back to an empty unloaded node.
                    if let Ok((processor, instance, bundle)) =
                        load_plugin_from_path(&path, None, None, 0)
                    {
                        let node = build_clap_node_from_instance(processor, instance, bundle);
                        return node;
                    }
                    bevy::log::error!("CLAP Host FAILED to load plugin from: {}", path.display());
                } else if let Some(path) = resolve_plugin_path(data) {
                    bevy::log::warn!("CLAP Host plugin path does not exist: {}", path.display());
                }
            }
        }
        self.spawn_audio_node()
    }

    fn default_state(&self) -> Box<dyn NodeState> {
        Box::new(ClapHostState::default())
    }

    fn deserialize_state_json(&self, raw_json: &str) -> Result<Box<dyn NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<ClapHostState>(
            self.name(),
            raw_json,
        )
    }

    fn setup_node_entity(&self, commands: &mut Commands, entity: Entity) {
        commands.entity(entity).insert(ClapHostState::default());
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        commands.entity(parent).with_children(|p| {
            spawn_load_button(p);
            spawn_status_label(p);
            spawn_open_editor_button(p);
            spawn_preset_controls(p);

            // Params Container
            p.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    width: Val::Percent(100.0),
                    margin: UiRect::top(Val::Px(10.0)),
                    ..default()
                },
                ClapParamsUiContainer,
            ));
        });
    }

    fn hydrate_node(
        &self,
        commands: &mut Commands,
        entity: Entity,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(state_meta) = node_data
            .metadata
            .get::<crate::core::metadata::PluginState>()
        {
            info!(
                "Hydrating CLAP node with persisted state ({} bytes)",
                state_meta.0.len()
            );
            let path_meta = node_data.metadata.get::<crate::core::metadata::FilePath>();
            let format = path_meta.as_ref().map_or(PluginFormat::CLAP, |p| {
                match p.0.extension().and_then(|s| s.to_str()) {
                    Some("vst3") => PluginFormat::VST3,
                    Some("component") => PluginFormat::AU,
                    Some("aax") => PluginFormat::AAX,
                    _ => PluginFormat::CLAP,
                }
            });
            commands.entity(entity).insert(ClapHostState {
                plugin_path: path_meta.map(|p| p.0.to_string_lossy().to_string()),
                plugin_state: Some(state_meta.0.clone()),
                plugin_format: format,
            });
        } else if let Some(path_meta) = node_data.metadata.get::<crate::core::metadata::FilePath>()
        {
            // Fallback for just path
            let path_str = path_meta.0.to_string_lossy().to_string();
            info!("Hydrating CLAP node with path: {}", path_str);
            let format = match path_meta.0.extension().and_then(|s| s.to_str()) {
                Some("vst3") => PluginFormat::VST3,
                Some("component") => PluginFormat::AU,
                Some("aax") => PluginFormat::AAX,
                _ => PluginFormat::CLAP,
            };
            commands.entity(entity).insert(ClapHostState {
                plugin_path: Some(path_str),
                plugin_state: None,
                plugin_format: format,
            });
        } else if let Some(state) = node_data.state.as_any().downcast_ref::<ClapHostState>() {
            commands.entity(entity).insert(state.clone());
        }
    }

    fn register_metadata(&self) {
        // SAFETY: Registering types in serde_anymap is safe for single-threaded code.
        use serde_anymap::serdeany::RegistryBuilder;
        // SAFETY: Registering types in serde_anymap uses global static state during initialization.
        unsafe {
            RegistryBuilder::register::<crate::core::metadata::FilePath>();
            RegistryBuilder::register::<crate::core::metadata::PluginState>();
        }
    }

    fn documentation(&self) -> &'static str {
        include_str!("../../../../../docs/modules/clap_host.md")
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_plugin_path(data: &crate::core::state::NodeData) -> Option<std::path::PathBuf> {
    if let Some(file_path) = data.metadata.get::<crate::core::metadata::FilePath>() {
        return Some(file_path.0.clone());
    }
    if let Some(state) = data.state.as_any().downcast_ref::<ClapHostState>()
        && let Some(path_str) = &state.plugin_path
    {
        return Some(std::path::PathBuf::from(path_str));
    }
    None
}

const DEFAULT_STEREO_CHANNELS: usize = 2;
const DEFAULT_AUDIO_IN_PORT: &str = "audio_in";
const DEFAULT_AUDIO_OUT_PORT: &str = "audio_out";

#[cfg(not(target_arch = "wasm32"))]
fn build_clap_node_from_instance(
    processor: clack_host::process::StartedPluginAudioProcessor<super::audio_logic::TonaRackHost>,
    mut instance: clack_host::prelude::PluginInstance<super::audio_logic::TonaRackHost>,
    bundle: std::sync::Arc<clack_host::bundle::PluginBundle>,
) -> Box<dyn audio_engine::graph::GraphNode> {
    let (input_port_configs, output_port_configs) = query_audio_port_configs(&mut instance);

    // Leak the instance for headless/test environments where we don't have ClapInstances resource
    Box::leak(Box::new(instance));
    // Entity is assigned later when the node is inserted into the ECS world.
    Box::new(
        ClapNode::new(
            Some(processor),
            Some(bundle),
            input_port_configs,
            output_port_configs,
            Entity::PLACEHOLDER,
            None,
            None,
        )
        .expect("ClapNode::new failed with a loaded plugin"),
    )
}

#[cfg(not(target_arch = "wasm32"))]
fn query_audio_port_configs(
    instance: &mut clack_host::prelude::PluginInstance<super::audio_logic::TonaRackHost>,
) -> (
    Vec<clack_host_node::AudioPortConfig>,
    Vec<clack_host_node::AudioPortConfig>,
) {
    let mut input_port_configs = Vec::new();
    let mut output_port_configs = Vec::new();

    let mut plugin_handle = instance.plugin_handle();
    if let Some(audio_ports_ext) =
        plugin_handle.get_extension::<clack_extensions::audio_ports::PluginAudioPorts>()
    {
        let mut buf = clack_extensions::audio_ports::AudioPortInfoBuffer::new();
        collect_port_configs(
            &audio_ports_ext,
            &mut plugin_handle,
            true,
            &mut buf,
            &mut input_port_configs,
        );
        collect_port_configs(
            &audio_ports_ext,
            &mut plugin_handle,
            false,
            &mut buf,
            &mut output_port_configs,
        );
    } else {
        input_port_configs.push(clack_host_node::AudioPortConfig {
            name: DEFAULT_AUDIO_IN_PORT.into(),
            channels: DEFAULT_STEREO_CHANNELS,
        });
        output_port_configs.push(clack_host_node::AudioPortConfig {
            name: DEFAULT_AUDIO_OUT_PORT.into(),
            channels: DEFAULT_STEREO_CHANNELS,
        });
    }

    (input_port_configs, output_port_configs)
}

#[cfg(not(target_arch = "wasm32"))]
fn collect_port_configs(
    audio_ports_ext: &clack_extensions::audio_ports::PluginAudioPorts,
    plugin_handle: &mut clack_host::plugin::PluginMainThreadHandle,
    is_input: bool,
    buf: &mut clack_extensions::audio_ports::AudioPortInfoBuffer,
    configs: &mut Vec<clack_host_node::AudioPortConfig>,
) {
    let count = audio_ports_ext.count(plugin_handle, is_input);
    for i in 0..count {
        if let Some(info) = audio_ports_ext.get(plugin_handle, i, is_input, buf) {
            configs.push(clack_host_node::AudioPortConfig {
                name: String::from_utf8_lossy(info.name).into_owned(),
                channels: info.channel_count as usize,
            });
        }
    }
}
