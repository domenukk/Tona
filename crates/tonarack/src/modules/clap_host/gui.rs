use bevy::prelude::*;

use super::components::{ClapGuiEventReceiver, ClapInstances, PluginEditorWindow};

#[cfg(not(target_arch = "wasm32"))]
pub fn attach_plugin_gui_to_window(
    q_new_windows: Query<(Entity, &PluginEditorWindow), Added<PluginEditorWindow>>,
    winit_windows: Option<NonSend<bevy::winit::WinitWindows>>,
    mut instances: NonSendMut<ClapInstances>,
    mut q_windows: Query<&mut Window>,
) {
    if q_new_windows.is_empty() {
        return;
    }
    let Some(winit_windows) = winit_windows else {
        bevy::log::debug!("attach_plugin_gui_to_window: No WinitWindows resource");
        return;
    };
    for (window_entity, editor_window) in &q_new_windows {
        bevy::log::debug!(
            "attach_plugin_gui_to_window: Found new PluginEditorWindow for entity {:?}",
            editor_window.plugin_entity
        );
        if let Some(winit_window) = winit_windows.get_window(window_entity) {
            bevy::log::debug!("attach_plugin_gui_to_window: Got winit_window");
            if let Some(crate::modules::clap_host::components::ClapInstanceData {
                instance,
                gui_wrapper: gui_wrapper_opt,
                ..
            }) = instances.map.get_mut(&editor_window.plugin_entity)
            {
                if let Some(wrapper) = gui_wrapper_opt {
                    let mut handle = instance.plugin_handle();
                    match wrapper.open_embedded(&mut handle, &**winit_window) {
                        Ok(size) => {
                            bevy::log::debug!(
                                "attach_plugin_gui_to_window: open_embedded success!"
                            );
                            if let Ok(mut win) = q_windows.get_mut(window_entity) {
                                win.resolution
                                    .set_physical_resolution(size.width, size.height);
                            }
                        }
                        Err(e) => bevy::log::error!("Failed to open embedded GUI: {e:?}"),
                    }
                } else {
                    bevy::log::debug!("attach_plugin_gui_to_window: gui_wrapper_opt is None");
                }
            } else {
                bevy::log::debug!("attach_plugin_gui_to_window: plugin instance not found");
            }
        } else {
            bevy::log::debug!(
                "attach_plugin_gui_to_window: winit_window NOT found for window_entity {:?}",
                window_entity
            );
        }
    }
}

pub fn handle_plugin_window_close(
    closed_events: Option<bevy::prelude::MessageReader<bevy::window::WindowClosed>>,
    q_plugin_windows: Query<&PluginEditorWindow>,
    #[cfg(not(target_arch = "wasm32"))] mut instances: NonSendMut<ClapInstances>,
) {
    let Some(mut closed_events) = closed_events else {
        return;
    };
    for event in closed_events.read() {
        if let Ok(editor_window) = q_plugin_windows.get(event.window) {
            #[cfg(not(target_arch = "wasm32"))]
            {
                if let Some(crate::modules::clap_host::components::ClapInstanceData {
                    instance,
                    gui_wrapper: gui_wrapper_opt,
                    ..
                }) = instances.map.get_mut(&editor_window.plugin_entity)
                    && let Some(wrapper) = gui_wrapper_opt
                {
                    let mut handle = instance.plugin_handle();
                    wrapper.destroy(&mut handle);
                }
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn handle_host_gui_events(
    gui_events: Option<Res<ClapGuiEventReceiver>>,
    mut instances: NonSendMut<ClapInstances>,
) {
    let Some(gui_events) = gui_events else {
        return;
    };
    while let Ok(event) = gui_events.0.try_recv() {
        match event {
            clack_host_node::HostGuiEvent::Closed(id, _) => {
                let entity = Entity::from_bits(id);
                if let Some(crate::modules::clap_host::components::ClapInstanceData {
                    gui_wrapper: Some(wrapper),
                    ..
                }) = instances.map.get_mut(&entity)
                {
                    wrapper.is_open = false;
                }
            }
            clack_host_node::HostGuiEvent::RequestResize(_, size) => {
                // Ignore for now or print
                bevy::log::info!("Plugin requested resize to {}x{}", size.width, size.height);
            }
            _ => {}
        }
    }
}
