use bevy::prelude::*;
use vut::Interaction;

use super::components::{
    ClapActivePreset, ClapBrowsePresetsButton, ClapDestructionSender, ClapHostParamEventSender,
    ClapHostState, ClapInstances, ClapLoadPresetButton, ClapParam, ClapParamUpdateReceiver,
    ClapParamUpdateSender, ClapPresetAState, ClapPresetBState, ClapSavePresetButton,
};
#[cfg(not(target_arch = "wasm32"))]
use crate::audio::graph::{NodeId, PendingProcessor};

type RestorePluginQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static ClapHostState),
    (Changed<ClapHostState>, Without<PendingProcessor>),
>;

pub fn restore_plugins_from_state(
    query: RestorePluginQuery,
    #[cfg(not(target_arch = "wasm32"))] mut commands: Commands,
    #[cfg(target_arch = "wasm32")] _: Commands,
    #[cfg(not(target_arch = "wasm32"))] mut instances: NonSendMut<ClapInstances>,
    #[cfg(not(target_arch = "wasm32"))] sender: Res<ClapParamUpdateSender>,
    #[cfg(not(target_arch = "wasm32"))] gui_sender: Res<
        crate::modules::clap_host::components::ClapGuiEventSender,
    >,
    #[cfg(not(target_arch = "wasm32"))] dest_sender: Res<ClapDestructionSender>,
    #[cfg(not(target_arch = "wasm32"))] host_param_sender: Res<ClapHostParamEventSender>,
) {
    for (entity, state) in query {
        if let Some(path_str) = &state.plugin_path {
            #[cfg(not(target_arch = "wasm32"))]
            {
                if !instances.map.contains_key(&entity) {
                    debug!("Restoring plugin from state: {path_str}");
                    let path = std::path::PathBuf::from(path_str);
                    if path.exists() {
                        crate::modules::clap_host::loader::perform_plugin_load(
                            crate::modules::clap_host::loader::PluginLoadRequest {
                                entity,
                                path: &path,
                                initial_state: state.plugin_state.as_deref(),
                                format: state.plugin_format,
                                param_sender: Some(sender.0.clone()),
                                destruction_sender: Some(dest_sender.0.clone()),
                                #[cfg(not(target_arch = "wasm32"))]
                                gui_sender: Some(gui_sender.0.clone()),
                                #[cfg(not(target_arch = "wasm32"))]
                                host_param_sender: Some(host_param_sender.0.clone()),
                            },
                            &mut commands,
                            &mut instances,
                        );
                    } else {
                        warn!("Plugin path does not exist: {path_str}");
                    }
                }
            }
        }
    }
}

pub fn sync_plugin_state_system(
    mut node_query: Query<(Entity, &NodeId, &mut ClapHostState)>,
    #[cfg(not(target_arch = "wasm32"))] mut instances: NonSendMut<ClapInstances>,
    mut tonarack_state: ResMut<crate::core::state::TonaRackState>,
    save_events: bevy::prelude::MessageReader<crate::audio::persistence::SaveGraphEvent>,
    export_events: bevy::prelude::MessageReader<crate::audio::persistence::ExportEvent>,
) {
    if save_events.is_empty() && export_events.is_empty() {
        return;
    }

    #[cfg(not(target_arch = "wasm32"))]
    for (entity, node_id, mut host_state) in &mut node_query {
        if let Some(crate::modules::clap_host::components::ClapInstanceData { instance, .. }) =
            instances.map.get_mut(&entity)
        {
            use std::io::Cursor;

            let mut buffer = Vec::new();
            let mut success = false;

            if let Some(state_ext) = instance.access_handler(|h| h.state) {
                let mut handle = instance.plugin_handle();
                let mut cursor = Cursor::new(&mut buffer);
                if let Err(e) = state_ext.save(&mut handle, &mut cursor) {
                    error!("Failed to save plugin state for node {}: {}", node_id.0, e);
                } else {
                    success = true;
                }
            }

            if success {
                host_state.plugin_state = Some(buffer.clone());

                if let Some(node_data) = tonarack_state.nodes.get_mut(&node_id.0) {
                    node_data
                        .metadata
                        .insert(crate::core::metadata::PluginState(buffer));
                    if let Some(saved_state) = host_state.plugin_state.as_ref() {
                        info!(
                            "Synced plugin state for node {} ({} bytes)",
                            node_id.0,
                            saved_state.len()
                        );
                    } else {
                        warn!("Plugin state missing after sync for node {}", node_id.0);
                    }
                }
            }
        }
    }
}

pub fn handle_param_updates(
    receiver: Res<ClapParamUpdateReceiver>,
    mut q_params: Query<&mut ClapParam>,
    q_children: Query<&Children>,
) {
    while let Ok((entity_bits, param_id, value)) = receiver.0.try_recv() {
        let entity = Entity::from_bits(entity_bits);
        if let Ok(children) = q_children.get(entity) {
            for child in children {
                if let Ok(mut param) = q_params.get_mut(*child)
                    && param.id == param_id
                {
                    param.value = value;
                }
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
type SavePresetQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Interaction),
    (Changed<Interaction>, With<ClapSavePresetButton>),
>;

#[cfg(not(target_arch = "wasm32"))]
type LoadPresetQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Interaction),
    (Changed<Interaction>, With<ClapLoadPresetButton>),
>;

#[cfg(not(target_arch = "wasm32"))]
#[derive(bevy::ecs::system::SystemParam)]
pub struct PresetQueries<'w, 's> {
    pub preset_a_q: Query<'w, 's, &'static mut ClapPresetAState>,
    pub preset_b_q: Query<'w, 's, &'static mut ClapPresetBState>,
    pub node_query: Query<'w, 's, (Entity, &'static NodeId)>,
    pub parent_query: Query<'w, 's, &'static ChildOf>,
}

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Debug for PresetQueries<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PresetQueries").finish_non_exhaustive()
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn handle_preset_buttons(
    interaction_query_save: SavePresetQuery,
    interaction_query_load: LoadPresetQuery,
    mut interaction_query_ab: Query<
        (
            Entity,
            &Interaction,
            &mut ClapActivePreset,
            &mut BackgroundColor,
        ),
        Changed<Interaction>,
    >,
    mut commands: Commands,
    mut instances: NonSendMut<ClapInstances>,
    mut queries: PresetQueries,
) {
    handle_save_preset(&interaction_query_save, &mut instances, &queries);
    handle_load_preset(&interaction_query_load, &mut instances, &queries);
    handle_ab_toggle(
        &mut interaction_query_ab,
        &mut commands,
        &mut instances,
        &mut queries,
    );
}

#[cfg(not(target_arch = "wasm32"))]
fn find_node_ancestor(
    start_entity: Entity,
    node_query: &Query<(Entity, &NodeId)>,
    parent_query: &Query<&ChildOf>,
) -> Option<Entity> {
    const MAX_DEPTH: usize = 10;
    let mut current = start_entity;
    for _ in 0..MAX_DEPTH {
        if let Ok((e, _)) = node_query.get(current) {
            return Some(e);
        }
        if let Ok(parent) = parent_query.get(current) {
            current = parent.0;
        } else {
            break;
        }
    }
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn handle_save_preset(
    query: &SavePresetQuery,
    instances: &mut NonSendMut<ClapInstances>,
    preset_queries: &PresetQueries,
) {
    for (btn_entity, interaction) in query {
        if *interaction == Interaction::Pressed
            && let Some(entity) = find_node_ancestor(
                btn_entity,
                &preset_queries.node_query,
                &preset_queries.parent_query,
            )
            && let Some(crate::modules::clap_host::components::ClapInstanceData {
                instance, ..
            }) = instances.map.get_mut(&entity)
            && let Some(state_ext) = instance.access_handler(|h| h.state)
        {
            let mut handle = instance.plugin_handle();
            let mut buffer = Vec::new();
            let mut cursor = std::io::Cursor::new(&mut buffer);
            if state_ext.save(&mut handle, &mut cursor).is_ok()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Preset", &["vpreset"])
                    .save_file()
                && let Err(e) = std::fs::write(&path, buffer)
            {
                error!("Failed to save preset to {:?}: {}", path, e);
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn handle_load_preset(
    query: &LoadPresetQuery,
    instances: &mut NonSendMut<ClapInstances>,
    preset_queries: &PresetQueries,
) {
    for (btn_entity, interaction) in query {
        if *interaction == Interaction::Pressed
            && let Some(entity) = find_node_ancestor(
                btn_entity,
                &preset_queries.node_query,
                &preset_queries.parent_query,
            )
            && let Some(crate::modules::clap_host::components::ClapInstanceData {
                instance, ..
            }) = instances.map.get_mut(&entity)
            && let Some(state_ext) = instance.access_handler(|h| h.state)
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Preset", &["vpreset"])
                .pick_file()
        {
            match std::fs::read(&path) {
                Ok(buffer) => {
                    let mut handle = instance.plugin_handle();
                    let mut cursor = std::io::Cursor::new(&buffer);
                    if let Err(e) = state_ext.load(&mut handle, &mut cursor) {
                        error!("Failed to load plugin state from {:?}: {}", path, e);
                    }
                }
                Err(err) => {
                    warn!("Failed to read plugin preset {:?}: {err}", path);
                }
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn handle_ab_toggle(
    query: &mut Query<
        (
            Entity,
            &Interaction,
            &mut ClapActivePreset,
            &mut BackgroundColor,
        ),
        Changed<Interaction>,
    >,
    commands: &mut Commands,
    instances: &mut NonSendMut<ClapInstances>,
    preset_queries: &mut PresetQueries,
) {
    for (btn_entity, interaction, mut active_preset, mut bg_color) in query {
        if *interaction == Interaction::Pressed
            && let Some(entity) = find_node_ancestor(
                btn_entity,
                &preset_queries.node_query,
                &preset_queries.parent_query,
            )
            && let Some(crate::modules::clap_host::components::ClapInstanceData {
                instance, ..
            }) = instances.map.get_mut(&entity)
            && let Some(state_ext) = instance.access_handler(|h| h.state)
        {
            let mut handle = instance.plugin_handle();
            let mut current_buffer = Vec::new();
            let mut current_cursor = std::io::Cursor::new(&mut current_buffer);
            if let Err(e) = state_ext.save(&mut handle, &mut current_cursor) {
                error!("Failed to save current plugin state; preserving A/B slot: {e}");
                continue;
            }

            if active_preset.0 {
                save_and_swap_preset(
                    commands,
                    entity,
                    &current_buffer,
                    &mut preset_queries.preset_a_q,
                );
                load_preset_state(&state_ext, &mut handle, &preset_queries.preset_b_q, entity);
                active_preset.0 = false;
                *bg_color = BackgroundColor(Color::srgb(0.5, 0.2, 0.2));
            } else {
                save_and_swap_preset(
                    commands,
                    entity,
                    &current_buffer,
                    &mut preset_queries.preset_b_q,
                );
                load_preset_state(&state_ext, &mut handle, &preset_queries.preset_a_q, entity);
                active_preset.0 = true;
                *bg_color = BackgroundColor(Color::srgb(0.2, 0.5, 0.2));
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn save_and_swap_preset<
    T: Component<Mutability = bevy::ecs::component::Mutable>
        + std::ops::DerefMut<Target = Vec<u8>>
        + From<Vec<u8>>,
>(
    commands: &mut Commands,
    entity: Entity,
    buffer: &[u8],
    query: &mut Query<&mut T>,
) {
    if query.get(entity).is_err() {
        commands.entity(entity).insert(T::from(buffer.to_vec()));
    } else if let Ok(mut state) = query.get_mut(entity) {
        state.deref_mut().clone_from(&buffer.to_vec());
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn load_preset_state<
    T: Component<Mutability = bevy::ecs::component::Mutable> + std::ops::Deref<Target = Vec<u8>>,
>(
    state_ext: &clack_extensions::state::PluginState,
    handle: &mut clack_host::plugin::PluginMainThreadHandle,
    query: &Query<&mut T>,
    entity: Entity,
) {
    if let Ok(state) = query.get(entity) {
        let mut load_cursor = std::io::Cursor::new(&**state);
        if let Err(e) = state_ext.load(handle, &mut load_cursor) {
            error!("Failed to load preset state: {}", e);
        }
    }
}

pub type BrowsePresetsQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Interaction),
    (Changed<Interaction>, With<ClapBrowsePresetsButton>),
>;

/// System to handle clicks on the Browse Presets button.
pub fn handle_browse_presets_button(
    interaction_query: BrowsePresetsQuery,
    mut file_browser_query: Query<&mut crate::ui::file_browser::FileBrowserState>,
    node_query: Query<(Entity, &NodeId, &ClapHostState)>,
    parent_query: Query<&ChildOf>,
) {
    let get_node_entity = |start_entity: Entity| -> Option<Entity> {
        let mut current = start_entity;
        for _ in 0..10 {
            if let Ok((e, _, _)) = node_query.get(current) {
                return Some(e);
            }
            if let Ok(parent) = parent_query.get(current) {
                current = parent.0;
            } else {
                break;
            }
        }
        None
    };

    for (btn_entity, interaction) in &interaction_query {
        if *interaction == Interaction::Pressed
            && let Some(entity) = get_node_entity(btn_entity)
            && let Ok((_, _, host_state)) = node_query.get(entity)
            && let Some(plugin_path) = &host_state.plugin_path
        {
            let Some(plugin_name) = std::path::Path::new(plugin_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
            else {
                warn!("Invalid or empty plugin stem for path '{plugin_path}'");
                continue;
            };

            let presets_path = std::path::PathBuf::from("assets/presets").join(plugin_name);

            // Create the directory if it doesn't exist
            if let Err(e) = std::fs::create_dir_all(&presets_path) {
                error!(
                    "Failed to create presets directory {:?}: {}",
                    presets_path, e
                );
            }

            for mut file_browser in &mut file_browser_query {
                file_browser.current_path.clone_from(&presets_path);
                file_browser.target_plugin = Some(entity);
                info!(
                    "Navigated file browser to: {:?} for plugin {:?}",
                    presets_path, entity
                );
            }
        }
    }
}
