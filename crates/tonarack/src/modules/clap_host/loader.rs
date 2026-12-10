use bevy::prelude::*;
use clack_extensions::params::ParamInfoBuffer;
use clack_host::prelude::*;

use super::{
    audio_logic::{
        ClapNode, ClapProcessor, TonaRackHost, TonaRackHostMainThread, TonaRackHostShared,
    },
    components::{ClapCpuUsage, ClapInstances, ClapParam, PluginFormat, PluginHasGui},
};
use crate::audio::graph::PendingProcessor;

/// Default number of audio channels for fallback port configuration.
const DEFAULT_AUDIO_CHANNELS: usize = 2;
/// Canonical fallback audio input port name when a CLAP plugin omits the audio-ports extension.
const DEFAULT_AUDIO_IN_PORT: &str = "audio_in";
/// Canonical fallback audio output port name when a CLAP plugin omits the audio-ports extension.
const DEFAULT_AUDIO_OUT_PORT: &str = "audio_out";

pub struct PluginLoadRequest<'a> {
    pub entity: Entity,
    pub path: &'a std::path::Path,
    pub initial_state: Option<&'a [u8]>,
    pub format: PluginFormat,
    pub param_sender: Option<crossbeam_channel::Sender<(u64, u32, f64)>>,
    pub destruction_sender: Option<
        crossbeam_channel::Sender<(
            u64,
            clack_host::process::StoppedPluginAudioProcessor<super::audio_logic::TonaRackHost>,
        )>,
    >,
    #[cfg(not(target_arch = "wasm32"))]
    pub gui_sender: Option<crossbeam_channel::Sender<clack_host_node::HostGuiEvent>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub host_param_sender: Option<crossbeam_channel::Sender<clack_host_node::HostParamEvent>>,
}

impl std::fmt::Debug for PluginLoadRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginLoadRequest").finish_non_exhaustive()
    }
}

/// Loads a non-CLAP plugin (VST3, AU, or unsupported format fallback).
fn load_non_clap_plugin(
    entity: Entity,
    path: &std::path::Path,
    format: PluginFormat,
    commands: &mut Commands,
    param_sender: Option<crossbeam_channel::Sender<(u64, u32, f64)>>,
    destruction_sender: Option<
        crossbeam_channel::Sender<(
            u64,
            clack_host::process::StoppedPluginAudioProcessor<super::audio_logic::TonaRackHost>,
        )>,
    >,
) {
    bevy::log::info!(
        "Attempting native support for {:?} plugin: {}",
        format,
        path.display()
    );
    match format {
        #[cfg(feature = "vst3")]
        PluginFormat::VST3 => {
            match audio_engine::modules::vst3::Vst3Node::new(path.to_string_lossy().as_ref()) {
                Ok(node) => {
                    commands
                        .entity(entity)
                        .insert(PendingProcessor(Box::new(node)));
                    bevy::log::info!("VST3 Plugin loaded successfully for node {entity:?}!");
                }
                Err(e) => bevy::log::error!("Failed to initialize VST3 plugin node: {}", e),
            }
        }
        #[cfg(not(feature = "vst3"))]
        PluginFormat::VST3 => {
            bevy::log::warn!("VST3 support not compiled in");
        }
        PluginFormat::AU => {
            let node = audio_engine::modules::au::AuNode::new();
            commands
                .entity(entity)
                .insert(PendingProcessor(Box::new(node)));
            bevy::log::info!("AU Plugin instantiated successfully for node {entity:?}!");
        }
        _ => {
            bevy::log::warn!(
                "Unsupported plugin format {:?}, creating passthrough node: {}",
                format,
                path.display()
            );
            match ClapNode::new(
                None,
                None,
                vec![],
                vec![],
                entity,
                param_sender,
                destruction_sender,
            ) {
                Ok(node) => {
                    commands
                        .entity(entity)
                        .insert(PendingProcessor(Box::new(node)));
                    bevy::log::info!(
                        "Passthrough node created for unsupported format on node {entity:?}"
                    );
                }
                Err(e) => bevy::log::error!("Failed to create passthrough node: {}", e),
            }
        }
    }
}

/// Queries audio port configurations from a CLAP plugin instance.
fn query_audio_port_configs(
    instance: &mut PluginInstance<TonaRackHost>,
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
        let num_ins = audio_ports_ext.count(&mut plugin_handle, true);
        for i in 0..num_ins {
            if let Some(info) = audio_ports_ext.get(&mut plugin_handle, i, true, &mut buf) {
                input_port_configs.push(clack_host_node::AudioPortConfig {
                    name: String::from_utf8_lossy(info.name).into_owned(),
                    channels: info.channel_count as usize,
                });
            }
        }
        let num_outs = audio_ports_ext.count(&mut plugin_handle, false);
        for i in 0..num_outs {
            if let Some(info) = audio_ports_ext.get(&mut plugin_handle, i, false, &mut buf) {
                output_port_configs.push(clack_host_node::AudioPortConfig {
                    name: String::from_utf8_lossy(info.name).into_owned(),
                    channels: info.channel_count as usize,
                });
            }
        }
    } else {
        input_port_configs.push(clack_host_node::AudioPortConfig {
            name: DEFAULT_AUDIO_IN_PORT.into(),
            channels: DEFAULT_AUDIO_CHANNELS,
        });
        output_port_configs.push(clack_host_node::AudioPortConfig {
            name: DEFAULT_AUDIO_OUT_PORT.into(),
            channels: DEFAULT_AUDIO_CHANNELS,
        });
    }

    (input_port_configs, output_port_configs)
}

/// Scans plugin parameters and spawns `ClapParam` entities as children of the node.
fn scan_plugin_parameters(
    instance: &mut PluginInstance<TonaRackHost>,
    entity: Entity,
    commands: &mut Commands,
) {
    let Some(params_ext) = instance.access_handler(|h| h.params) else {
        return;
    };

    let mut plugin_handle = instance.plugin_handle();
    let count = params_ext.count(&mut plugin_handle);
    let mut info_buf = ParamInfoBuffer::new();

    for i in 0..count {
        if let Some(info) = params_ext.get_info(&mut plugin_handle, i, &mut info_buf) {
            let child = commands
                .spawn(ClapParam {
                    id: u32::from(info.id),
                    name: String::from_utf8_lossy(info.name).to_string(),
                    min: info.min_value,
                    max: info.max_value,
                    default: info.default_value,
                    value: info.default_value,
                })
                .id();

            commands.entity(entity).add_child(child);
        }
    }
}

/// Restores plugin state from a serialized blob, if provided.
fn restore_plugin_state(instances: &mut ClapInstances, entity: Entity, blob: &[u8]) {
    use std::io::Cursor;

    let Some(crate::modules::clap_host::components::ClapInstanceData { instance, .. }) =
        instances.map.get_mut(&entity)
    else {
        return;
    };

    if let Some(state_ext) = instance.access_handler(|h| h.state) {
        let mut handle = instance.plugin_handle();
        let mut cursor = Cursor::new(blob);
        if let Err(e) = state_ext.load(&mut handle, &mut cursor) {
            error!("Failed to restore plugin state: {}", e);
        } else {
            info!("Restored plugin state ({} bytes)", blob.len());
        }
    } else {
        warn!("Plugin has state but does not support State extension!");
    }
}

pub fn perform_plugin_load(
    req: PluginLoadRequest,
    commands: &mut Commands,
    instances: &mut ClapInstances,
) {
    let entity = req.entity;
    let path = req.path;
    let format = req.format;
    let param_sender = req.param_sender;
    let destruction_sender = req.destruction_sender;
    #[cfg(not(target_arch = "wasm32"))]
    let gui_sender = req.gui_sender;
    #[cfg(not(target_arch = "wasm32"))]
    let host_param_sender = req.host_param_sender;
    #[cfg(target_arch = "wasm32")]
    let gui_sender = None;
    #[cfg(target_arch = "wasm32")]
    let host_param_sender = None;
    let initial_state = req.initial_state;

    if format != PluginFormat::CLAP {
        load_non_clap_plugin(
            entity,
            path,
            format,
            commands,
            param_sender,
            destruction_sender,
        );
        return;
    }

    let (processor, mut instance, bundle) =
        match load_plugin_from_path(path, gui_sender, host_param_sender, entity.to_bits()) {
            Ok(result) => result,
            Err(e) => {
                bevy::log::error!("Failed to load plugin from {}: {}", path.display(), e);
                return;
            }
        };

    let (input_port_configs, output_port_configs) = query_audio_port_configs(&mut instance);

    let mut node = match ClapNode::new(
        Some(processor),
        Some(bundle.clone()),
        input_port_configs,
        output_port_configs,
        entity,
        param_sender,
        destruction_sender,
    ) {
        Ok(n) => n,
        Err(e) => {
            bevy::log::error!("Failed to initialize plugin node graph: {}", e);
            return;
        }
    };

    node.cached_latency = query_plugin_latency(&mut instance);
    node.cached_tail = 0;

    let cpu_usage_arc = node.1.clone();
    commands
        .entity(entity)
        .insert(PendingProcessor(Box::new(node)))
        .insert(ClapCpuUsage(cpu_usage_arc));

    scan_plugin_parameters(&mut instance, entity, commands);
    register_plugin_instance(instances, entity, instance, bundle, commands);

    if let Some(blob) = initial_state {
        restore_plugin_state(instances, entity, blob);
    }

    bevy::log::info!("Plugin loaded successfully for node {entity:?}!");
}

/// Queries the latency value from a plugin's latency extension.
fn query_plugin_latency(instance: &mut PluginInstance<TonaRackHost>) -> u32 {
    let mut handle = instance.plugin_handle();
    if let Some(latency_ext) = handle.get_extension::<clack_extensions::latency::PluginLatency>() {
        latency_ext.get(&mut handle)
    } else {
        0
    }
}

/// Registers the plugin instance in the instance map and checks for GUI support.
fn register_plugin_instance(
    instances: &mut ClapInstances,
    entity: Entity,
    instance: PluginInstance<TonaRackHost>,
    bundle: std::sync::Arc<clack_host::bundle::PluginBundle>,
    commands: &mut Commands,
) {
    instances.map.insert(
        entity,
        crate::modules::clap_host::components::ClapInstanceData {
            instance,
            gui_wrapper: None,
            bundle,
        },
    );

    if let Some(crate::modules::clap_host::components::ClapInstanceData { instance: inst, .. }) =
        instances.map.get(&entity)
        && inst.access_handler(|h| h.gui.is_some())
    {
        commands.entity(entity).insert(PluginHasGui);
    }
}

/// # Errors
///
/// Returns an error if the plugin fails to load or initialize.
pub fn load_plugin_from_path(
    path: &std::path::Path,
    #[cfg(not(target_arch = "wasm32"))] gui_sender: Option<
        crossbeam_channel::Sender<clack_host_node::HostGuiEvent>,
    >,
    #[cfg(not(target_arch = "wasm32"))] host_param_sender: Option<
        crossbeam_channel::Sender<clack_host_node::HostParamEvent>,
    >,
    owner_id: u64,
) -> Result<
    (
        ClapProcessor,
        PluginInstance<TonaRackHost>,
        std::sync::Arc<clack_host::bundle::PluginBundle>,
    ),
    String,
> {
    let bundle = load_plugin_bundle(path)?;
    let bundle = std::sync::Arc::new(bundle);

    let factory = bundle.get_plugin_factory().ok_or("No plugin factory")?;
    let plugin_count = factory.plugin_count();
    if plugin_count == 0 {
        return Err("No plugins in bundle".to_string());
    }

    let descriptor = factory
        .plugin_descriptor(0)
        .ok_or("Failed to get plugin descriptor")?;
    let id = descriptor.id().ok_or("Plugin has no ID")?;

    let (instance, processor) = create_plugin_instance(
        &bundle,
        id,
        owner_id,
        #[cfg(not(target_arch = "wasm32"))]
        gui_sender,
        #[cfg(not(target_arch = "wasm32"))]
        host_param_sender,
    )?;

    Ok((processor, instance, bundle))
}

fn load_plugin_bundle(path: &std::path::Path) -> Result<clack_host::bundle::PluginBundle, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        // SAFETY: Loading a plugin bundle involves FFI. We trust the path is valid and the plugin behaves.
        unsafe {
            clack_host::bundle::PluginBundle::load(path)
                .map_err(|e| format!("Bundle load error: {e}"))
        }
    }

    #[cfg(target_arch = "wasm32")]
    {
        core::hint::black_box(path);
        // SAFETY: Loading plugin bundle from raw entry involves FFI.
        unsafe {
            clack_host::bundle::PluginBundle::load_from_raw(
                &clack_plugin_polysynth::clap_entry,
                core::ffi::CStr::from_bytes_with_nul_unchecked(b"/\0"),
            )
            .map_err(|e| format!("Bundle load error: {e}"))
        }
    }
}

const DEFAULT_SAMPLE_RATE: f64 = 44100.0;
const MIN_FRAMES: u32 = 1;
const MAX_FRAMES: u32 = 4096;

fn create_plugin_instance(
    bundle: &std::sync::Arc<clack_host::bundle::PluginBundle>,
    id: &core::ffi::CStr,
    owner_id: u64,
    #[cfg(not(target_arch = "wasm32"))] gui_sender: Option<
        crossbeam_channel::Sender<clack_host_node::HostGuiEvent>,
    >,
    #[cfg(not(target_arch = "wasm32"))] host_param_sender: Option<
        crossbeam_channel::Sender<clack_host_node::HostParamEvent>,
    >,
) -> Result<(PluginInstance<TonaRackHost>, ClapProcessor), String> {
    let host_info = clack_host::host::HostInfo::new("TonaRack", "Tona", "0.1.0", "http://tona.com")
        .map_err(|e| format!("Host info error: {e}"))?;

    #[cfg(not(target_arch = "wasm32"))]
    let sender_clone = gui_sender;
    #[cfg(not(target_arch = "wasm32"))]
    let host_param_sender_clone = host_param_sender;

    let mut instance = PluginInstance::<TonaRackHost>::new(
        move |()| {
            #[cfg(not(target_arch = "wasm32"))]
            let gui = sender_clone.clone();
            #[cfg(not(target_arch = "wasm32"))]
            let params = host_param_sender_clone.clone();
            #[cfg(target_arch = "wasm32")]
            let gui = None;
            #[cfg(target_arch = "wasm32")]
            let params = None;
            TonaRackHostShared::new(owner_id, gui, params)
        },
        |shared| TonaRackHostMainThread::new(shared),
        bundle,
        id,
        &host_info,
    )
    .map_err(|e| format!("Instantiate error: {e}"))?;

    let config = clack_host::prelude::PluginAudioConfiguration {
        sample_rate: DEFAULT_SAMPLE_RATE,
        min_frames_count: MIN_FRAMES,
        max_frames_count: MAX_FRAMES,
    };

    let processor = instance
        .activate(
            |shared, _| clack_host_node::TonaRackHostAudioProcessor { shared },
            config,
        )
        .map_err(|e| format!("Activate error: {e}"))?
        .start_processing()
        .map_err(|e| format!("Start processing error: {e}"))?;

    Ok((instance, processor))
}
