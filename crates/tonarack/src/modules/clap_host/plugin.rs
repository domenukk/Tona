use bevy::prelude::*;

#[cfg(not(target_arch = "wasm32"))]
use super::gui::{attach_plugin_gui_to_window, handle_host_gui_events, handle_plugin_window_close};
use super::{
    components::{
        ClapDestructionReceiver, ClapDestructionSender, ClapGuiEventReceiver, ClapGuiEventSender,
        ClapHostParamEventReceiver, ClapHostParamEventSender, ClapHostState, ClapInstances,
        ClapParamUpdateReceiver, ClapParamUpdateSender, PluginFormat,
    },
    persistence::{
        handle_browse_presets_button, handle_param_updates, handle_preset_buttons,
        restore_plugins_from_state, sync_plugin_state_system,
    },
    ui::{
        ClapHostSystemParams, handle_clap_param_interaction, handle_load_plugin_button,
        handle_open_editor_button, update_open_editor_visibility, update_params_container,
        update_plugin_status_text,
    },
};

#[derive(Debug)]
pub struct ClapHostPlugin;

impl Plugin for ClapHostPlugin {
    fn build(&self, app: &mut App) {
        let (tx, rx) = crossbeam_channel::unbounded();
        let (dest_tx, dest_rx) = crossbeam_channel::unbounded();
        app.insert_resource(ClapParamUpdateSender(tx))
            .insert_resource(ClapParamUpdateReceiver(rx))
            .insert_resource(ClapDestructionSender(dest_tx))
            .insert_resource(ClapDestructionReceiver(dest_rx));

        #[cfg(not(target_arch = "wasm32"))]
        {
            let (gui_tx, gui_rx) = crossbeam_channel::unbounded();
            let (host_param_tx, host_param_rx) = crossbeam_channel::unbounded();
            app.insert_resource(ClapGuiEventSender(gui_tx))
                .insert_resource(ClapGuiEventReceiver(gui_rx))
                .insert_resource(ClapHostParamEventSender(host_param_tx))
                .insert_resource(ClapHostParamEventReceiver(host_param_rx));
        }

        // Ensure InstantiatePluginEvent is registered even in headless mode where vut plugin is missing
        app.add_message::<vut_audio::widgets::plugin_manager::InstantiatePluginEvent>();

        app.init_non_send::<ClapInstances>().add_systems(
            Update,
            (
                handle_load_plugin_button,
                handle_open_editor_button,
                update_params_container,
                handle_clap_param_interaction,
                update_plugin_status_text,
                update_open_editor_visibility,
                restore_plugins_from_state,
                sync_plugin_state_system
                    .before(crate::audio::persistence::save_state_system)
                    .before(crate::audio::persistence::export_system),
                handle_param_updates,
                handle_preset_buttons,
                handle_browse_presets_button,
                handle_instantiate_plugin_event,
                handle_plugin_destruction,
            ),
        );

        #[cfg(not(target_arch = "wasm32"))]
        {
            app.add_systems(
                Update,
                (
                    attach_plugin_gui_to_window,
                    handle_plugin_window_close,
                    handle_host_gui_events,
                    handle_host_param_events,
                ),
            );
        }
    }
}
pub fn handle_plugin_destruction(
    mut instances: NonSendMut<ClapInstances>,
    receiver: Res<ClapDestructionReceiver>,
) {
    for (owner_id, stopped) in receiver.0.try_iter() {
        let entity = Entity::from_bits(owner_id);
        if let Some(crate::modules::clap_host::components::ClapInstanceData {
            instance,
            bundle,
            ..
        }) = instances.map.remove(&entity)
        {
            // stopped processor, instance, and bundle are dropped here
            drop(stopped);
            drop(instance);
            drop(bundle);
            bevy::log::info!("Successfully unloaded CLAP plugin for entity {:?}", entity);
        }
    }
}

pub fn handle_instantiate_plugin_event(
    mut events: bevy::prelude::MessageReader<
        vut_audio::widgets::plugin_manager::InstantiatePluginEvent,
    >,
    mut commands: Commands,
    #[cfg(not(target_arch = "wasm32"))] mut host_params: ClapHostSystemParams,
) {
    for event in events.read() {
        bevy::log::info!("Instantiating plugin: {}", event.path);
        let path = std::path::PathBuf::from(&event.path);
        let uuid = uuid::Uuid::new_v4();

        let format = match path.extension().and_then(|s| s.to_str()) {
            Some("vst3") => PluginFormat::VST3,
            Some("component") => PluginFormat::AU,
            Some("aax") => PluginFormat::AAX,
            _ => PluginFormat::CLAP,
        };

        let module_type = match format {
            PluginFormat::VST3 => "SandboxedVst3",
            PluginFormat::AU => "AudioUnit",
            _ => "CLAP Host",
        };

        let entity_cmds = commands.spawn((
            crate::audio::graph::NodeId(uuid),
            crate::core::module::ModuleTypeComponent(module_type.into()),
            ClapHostState {
                plugin_path: Some(event.path.clone()),
                plugin_state: None,
                plugin_format: format,
            },
        ));

        let entity = entity_cmds.id();

        crate::modules::clap_host::loader::perform_plugin_load(
            crate::modules::clap_host::loader::PluginLoadRequest {
                entity,
                path: &path,
                initial_state: None,
                format,
                param_sender: Some(host_params.sender.0.clone()),
                destruction_sender: Some(host_params.dest_sender.0.clone()),
                #[cfg(not(target_arch = "wasm32"))]
                gui_sender: Some(host_params.gui_sender.0.clone()),
                #[cfg(not(target_arch = "wasm32"))]
                host_param_sender: Some(host_params.host_param_sender.0.clone()),
            },
            &mut commands,
            &mut host_params.instances,
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn handle_host_param_events(
    mut instances: NonSendMut<ClapInstances>,
    receiver: Res<ClapHostParamEventReceiver>,
    node_query: Query<&crate::audio::graph::NodeId>,
    audio_backend: Option<Res<crate::audio::backend::AudioBackend>>,
) {
    let Some(backend) = audio_backend else {
        return;
    };
    for event in receiver.0.try_iter() {
        match event {
            clack_host_node::HostParamEvent::LatencyChanged(owner_id) => {
                let entity = Entity::from_bits(owner_id);
                if let Some(data) = instances.map.get_mut(&entity) {
                    let mut handle = data.instance.plugin_handle();
                    if let Some(latency_ext) =
                        handle.get_extension::<clack_extensions::latency::PluginLatency>()
                    {
                        let latency = latency_ext.get(&mut handle);
                        if let Ok(node_id) = node_query.get(entity)
                            && let Err(e) = backend.command_sender.try_send(
                                audio_engine::commands::AudioCommand::SendNodeMessage(
                                    (*node_id).into(),
                                    audio_engine::graph::GraphMessage::UpdateLatency(latency),
                                ),
                            )
                        {
                            warn!(
                                "Audio command channel full, dropping UpdateLatency message: {e:?}"
                            );
                        }
                    }
                }
            }
            clack_host_node::HostParamEvent::TailChanged(_)
            | clack_host_node::HostParamEvent::RequestFlush(_)
            | clack_host_node::HostParamEvent::Rescan(_, _)
            | clack_host_node::HostParamEvent::Clear(_, _, _) => {
                // Tail size is queried dynamically inside `process_buffer` on the audio thread;
                // flush/rescan/clear require no additional main-thread state updates here.
            }
        }
    }
}
