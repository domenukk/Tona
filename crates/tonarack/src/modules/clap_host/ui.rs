use std::fmt::Write as _;

use bevy::prelude::*;
use vut::{Button, Interaction, widget::Widget};

use super::components::{
    ClapABToggleButton, ClapActivePreset, ClapBrowsePresetsButton, ClapDestructionSender,
    ClapHostState, ClapInstances, ClapLoadPresetButton, ClapParam, ClapParamSlider,
    ClapParamUpdateSender, ClapParamsUiContainer, ClapSavePresetButton, LoadPluginButton,
    LoadPluginLabel, OpenEditorButton, PluginFormat, PluginHasGui, PluginStatusLabel,
};
#[cfg(not(target_arch = "wasm32"))]
use crate::audio::graph::NodeId;
use crate::ui::theme::Theme;

type ClapContainerFilter = (With<ClapParamsUiContainer>, Without<Children>);

const MAX_NODE_ANCESTOR_HOPS: usize = 8;

pub fn update_params_container(
    mut commands: Commands,
    q_containers: Query<(Entity, &ChildOf), ClapContainerFilter>,
    q_parents: Query<&ChildOf, Without<ClapParamsUiContainer>>,
    q_ui_node_id: Query<&NodeId>,
    q_logic_nodes: Query<(Entity, &NodeId, &Children), With<ClapHostState>>,
    q_params: Query<&ClapParam>,
) {
    for (container_entity, parent) in q_containers.iter() {
        let mut cursor = parent.0;
        let mut found_id = None;
        for _ in 0..MAX_NODE_ANCESTOR_HOPS {
            if let Ok(id) = q_ui_node_id.get(cursor) {
                found_id = Some(id);
                break;
            }
            if let Ok(next) = q_parents.get(cursor) {
                cursor = next.0;
            } else {
                break;
            }
        }
        let Some(target_id) = found_id else {
            continue;
        };

        let mut logic_children = None;
        for (_, id, children) in &q_logic_nodes {
            if id.0 == target_id.0 {
                logic_children = Some(children);
                break;
            }
        }

        let Some(children) = logic_children else {
            continue;
        };

        if !children.is_empty() {
            let mut param_entities: Vec<(Entity, &ClapParam)> = Vec::new();
            for child in children {
                if let Ok(p) = q_params.get(*child) {
                    param_entities.push((*child, p));
                }
            }
            param_entities.sort_by_key(|(_, p)| p.id);

            commands.entity(container_entity).with_children(|p| {
                for (param_entity, param) in param_entities {
                    let env = vut::environment::VutEnvironment::default();
                    let mut encoder = vut::widgets::encoder::Encoder::new(&param.name);
                    encoder = encoder.min(param.min as f32).max(param.max as f32);
                    let enc_e = encoder.spawn(p, &env);
                    p.commands()
                        .entity(enc_e)
                        .insert(ClapParamSlider { param_entity });
                }
            });
        }
    }
}

pub fn handle_clap_param_interaction(
    mut q_encoders: Query<(
        bevy::ecs::change_detection::Mut<vut::widgets::encoder::EncoderState>,
        &ClapParamSlider,
    )>,
    mut q_params: Query<&mut ClapParam>,
    backend: Res<crate::audio::backend::AudioBackend>,
    q_parent: Query<&ChildOf>,
    q_logic_nodes: Query<&NodeId, With<ClapHostState>>,
) {
    for (mut fader_state, slider) in &mut q_encoders {
        if let Ok(param) = q_params.get(slider.param_entity) {
            let param_val = param.value as f32;
            if (fader_state.current - param_val).abs() > f32::EPSILON && !fader_state.is_changed() {
                fader_state.current = param_val;
            }
        }
    }

    for (fader_state, slider) in &mut q_encoders {
        if !fader_state.is_changed() {
            continue;
        }
        if let Ok(mut param) = q_params.get_mut(slider.param_entity) {
            let new_val = f64::from(fader_state.current);
            if (param.value - new_val).abs() > f64::EPSILON {
                param.value = new_val;

                if let Ok(parent) = q_parent.get(slider.param_entity)
                    && let Ok(node_id) = q_logic_nodes.get(parent.0)
                    && let Err(e) = backend.command_sender.send(
                        crate::audio::backend::AudioCommand::UpdateParam(
                            (*node_id).into(),
                            param.id.to_string().into(),
                            new_val as f32,
                        ),
                    )
                {
                    error!("Failed to send UpdateParam command: {:?}", e);
                }
            }
        }
    }
}

type LoadPluginQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static Interaction), (Changed<Interaction>, With<LoadPluginButton>)>;

#[cfg(not(target_arch = "wasm32"))]
#[derive(bevy::ecs::system::SystemParam)]
pub struct ClapHostSystemParams<'w> {
    pub instances: NonSendMut<'w, ClapInstances>,
    pub sender: Res<'w, ClapParamUpdateSender>,
    pub gui_sender: Res<'w, crate::modules::clap_host::components::ClapGuiEventSender>,
    pub dest_sender: Res<'w, ClapDestructionSender>,
    pub host_param_sender: Res<'w, crate::modules::clap_host::components::ClapHostParamEventSender>,
}

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Debug for ClapHostSystemParams<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClapHostSystemParams")
            .finish_non_exhaustive()
    }
}

pub fn handle_load_plugin_button(
    interaction_query: LoadPluginQuery,
    parent_query: Query<&ChildOf>,
    mut node_query: Query<(
        Entity,
        &'static crate::audio::graph::NodeId,
        &'static mut ClapHostState,
    )>,
    mut tonarack_state: ResMut<crate::core::state::TonaRackState>,
    #[cfg(not(target_arch = "wasm32"))] mut commands: Commands,
    #[cfg(target_arch = "wasm32")] _: Commands,
    #[cfg(not(target_arch = "wasm32"))] mut host_params: ClapHostSystemParams,
) {
    for (btn_entity, interaction) in interaction_query {
        if *interaction == Interaction::Pressed {
            let mut current = btn_entity;
            let mut node_entity = None;

            for _ in 0..10 {
                if let Ok((e, _, _)) = node_query.get(current) {
                    node_entity = Some(e);
                    break;
                }
                if let Ok(parent) = parent_query.get(current) {
                    current = parent.0;
                } else {
                    break;
                }
            }

            if let Some(entity) = node_entity {
                #[cfg(not(target_arch = "wasm32"))]
                load_plugin_from_path(
                    entity,
                    &mut node_query,
                    &mut tonarack_state,
                    &mut commands,
                    &mut host_params,
                );

                #[cfg(target_arch = "wasm32")]
                bevy::log::warn!("CLAP hosting not supported on WASM (Node: {:?})", entity);
            } else {
                bevy::log::error!("Could not find parent NodeId for Load Plugin button!");
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn load_plugin_from_path(
    entity: Entity,
    node_query: &mut Query<(
        Entity,
        &'static crate::audio::graph::NodeId,
        &'static mut ClapHostState,
    )>,
    tonarack_state: &mut ResMut<crate::core::state::TonaRackState>,
    commands: &mut Commands,
    host_params: &mut ClapHostSystemParams,
) {
    if let Some(path) = rfd::FileDialog::new()
        .add_filter("CLAP Plugin", &["clap"])
        .add_filter("VST3 Plugin", &["vst3"])
        .add_filter("AU Plugin", &["component"])
        .add_filter("AAX Plugin", &["aax"])
        .pick_file()
    {
        bevy::log::info!("Loading plugin from: {}", path.display());
        let path_str = path.to_string_lossy().to_string();

        let format = match path.extension().and_then(|s| s.to_str()) {
            Some("vst3") => PluginFormat::VST3,
            Some("component") => PluginFormat::AU,
            Some("aax") => PluginFormat::AAX,
            _ => PluginFormat::CLAP,
        };

        if let Ok((_, node_id, mut state)) = node_query.get_mut(entity) {
            state.plugin_path = Some(path_str);
            state.plugin_state = None;
            state.plugin_format = format;

            if let Some(node_data) = tonarack_state.nodes.get_mut(&node_id.0) {
                node_data
                    .metadata
                    .insert(crate::core::metadata::FilePath(path.clone()));
                node_data
                    .metadata
                    .remove::<crate::core::metadata::PluginState>();
                info!("Persisted plugin path to metadata for node {}", node_id.0);
            }
        }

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
            commands,
            &mut host_params.instances,
        );
    }
}

type OpenEditorQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static Interaction), (Changed<Interaction>, With<OpenEditorButton>)>;

pub fn handle_open_editor_button(
    interaction_query: OpenEditorQuery,
    parent_query: Query<&ChildOf>,
    node_query: Query<(Entity, &NodeId)>,
    _: Commands,
    #[cfg(not(target_arch = "wasm32"))] mut instances: NonSendMut<ClapInstances>,
) {
    for (btn_entity, interaction) in interaction_query {
        if *interaction == Interaction::Pressed {
            let mut current = btn_entity;
            let mut node_entity = None;

            for _ in 0..10 {
                if let Ok((e, _)) = node_query.get(current) {
                    node_entity = Some(e);
                    break;
                }
                if let Ok(parent) = parent_query.get(current) {
                    current = parent.0;
                } else {
                    break;
                }
            }

            if let Some(entity) = node_entity {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    if let Some(crate::modules::clap_host::components::ClapInstanceData {
                        instance,
                        gui_wrapper,
                        ..
                    }) = instances.map.get_mut(&entity)
                    {
                        open_gui_for_plugin(entity, instance, gui_wrapper);
                    }
                }
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn open_gui_for_plugin(
    entity: Entity,
    instance: &mut clack_host::prelude::PluginInstance<super::audio_logic::TonaRackHost>,
    gui_wrapper_opt: &mut Option<super::gui_helpers::PluginGuiWrapper>,
) {
    let has_gui = instance.access_handler(|h| h.gui.is_some());

    if has_gui {
        if gui_wrapper_opt.is_none() {
            let gui_ext_opt = instance.access_handler(|h| h.gui);
            if let Some(gui_ext) = gui_ext_opt {
                let mut handle = instance.plugin_handle();
                let wrapper = super::gui_helpers::PluginGuiWrapper::new(gui_ext, &mut handle);
                *gui_wrapper_opt = Some(wrapper);
            }
        }

        if let Some(wrapper) = gui_wrapper_opt {
            let prefer_floating = if let Some(floating) = wrapper.needs_floating() {
                floating
            } else {
                bevy::log::debug!(
                    "CLAP GUI mode not yet negotiated for {entity:?}; defaulting to floating"
                );
                true
            };
            if wrapper.is_open {
                if prefer_floating {
                    let mut handle = instance.plugin_handle();
                    if let Err(e) = wrapper.open_floating(&mut handle) {
                        bevy::log::error!("Failed to reopen floating GUI: {e:?}");
                    }
                }
            } else {
                bevy::log::info!("Opening GUI for node {entity:?}");
                if prefer_floating {
                    let mut handle = instance.plugin_handle();
                    if let Err(e) = wrapper.open_floating(&mut handle) {
                        bevy::log::error!("Failed to open floating GUI: {e:?}");
                    }
                } else {
                    open_embedded_gui(entity, instance, wrapper);
                }
            }
        }
    } else {
        warn!("Plugin does not support GUI.");
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn open_embedded_gui(
    entity: Entity,
    instance: &mut clack_host::prelude::PluginInstance<super::audio_logic::TonaRackHost>,
    wrapper: &mut super::gui_helpers::PluginGuiWrapper,
) {
    struct WrapHandle(raw_window_handle::RawWindowHandle);
    impl raw_window_handle::HasWindowHandle for WrapHandle {
        fn window_handle(
            &self,
        ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            // SAFETY: The raw window handle is valid for the lifetime of the parent window.
            unsafe { Ok(raw_window_handle::WindowHandle::borrow_raw(self.0)) }
        }
    }
    impl raw_window_handle::HasDisplayHandle for WrapHandle {
        fn display_handle(
            &self,
        ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
            Err(raw_window_handle::HandleError::NotSupported)
        }
    }

    bevy::log::debug!("Opening GUI for node {entity:?} via baseview");
    let handle = crate::modules::clap_host::baseview_gui::spawn_baseview_window();

    let mut plugin_handle = instance.plugin_handle();
    match wrapper.open_embedded(&mut plugin_handle, &WrapHandle(handle)) {
        Ok(_) => bevy::log::info!("Successfully embedded GUI in baseview window"),
        Err(e) => bevy::log::error!("Failed to embed GUI in baseview window: {e:?}"),
    }
}

/// Maximum ancestor traversal depth when locating a CLAP editor button's owning `NodeId`.
const CLAP_EDITOR_ANCESTOR_DEPTH: usize = 10;

type OpenEditorDirtyParams<'w, 's> = (
    Query<'w, 's, (), Added<OpenEditorButton>>,
    Query<'w, 's, (), Added<PluginHasGui>>,
    RemovedComponents<'w, 's, PluginHasGui>,
    Local<'s, bool>,
);

pub fn update_open_editor_visibility(
    mut q_buttons: Query<(&mut Node, &ChildOf), With<OpenEditorButton>>,
    q_parents: Query<&ChildOf>,
    q_node_id: Query<&NodeId>,
    q_logic: Query<&NodeId, With<PluginHasGui>>,
    (q_added_btn, q_added_gui, mut removed_gui, mut initialized): OpenEditorDirtyParams,
) {
    let had_removed_gui = removed_gui.read().count() > 0;
    if *initialized && q_added_btn.is_empty() && q_added_gui.is_empty() && !had_removed_gui {
        return;
    }
    *initialized = true;

    for (mut node, parent) in &mut q_buttons {
        let mut ui_node_id = None;
        let mut current = parent.0;

        for _ in 0..CLAP_EDITOR_ANCESTOR_DEPTH {
            if let Ok(id) = q_node_id.get(current) {
                ui_node_id = Some(id);
                break;
            }
            if let Ok(p) = q_parents.get(current) {
                current = p.0;
            } else {
                break;
            }
        }

        let should_show =
            ui_node_id.is_some_and(|target_id| q_logic.iter().any(|id| id == target_id));
        let target_display = if should_show {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != target_display {
            node.display = target_display;
        }
    }
}

pub fn update_plugin_status_text(
    mut query: Query<(&ChildOf, &mut Text), With<PluginStatusLabel>>,
    q_parents: Query<&ChildOf, Without<PluginStatusLabel>>,
    node_query: Query<&ClapHostState>,
    (q_added_label, q_changed_state): (
        Query<(), Added<PluginStatusLabel>>,
        Query<(), Changed<ClapHostState>>,
    ),
    (mut scratch, mut initialized): (Local<String>, Local<bool>),
) {
    if *initialized && q_added_label.is_empty() && q_changed_state.is_empty() {
        return;
    }
    *initialized = true;

    for (parent, mut text) in &mut query {
        let mut cursor = parent.0;
        let mut found_state = None;
        for _ in 0..MAX_NODE_ANCESTOR_HOPS {
            if let Ok(state) = node_query.get(cursor) {
                found_state = Some(state);
                break;
            }
            if let Ok(next) = q_parents.get(cursor) {
                cursor = next.0;
            } else {
                break;
            }
        }
        if let Some(state) = found_state {
            scratch.clear();
            let write_res = if let Some(path) = &state.plugin_path {
                let name = std::path::Path::new(path)
                    .file_name()
                    .map_or(std::borrow::Cow::Borrowed("Unknown"), |s| {
                        s.to_string_lossy()
                    });
                write!(&mut *scratch, "Status: {name}")
            } else {
                write!(&mut *scratch, "Status: No Plugin Loaded")
            };
            if let Err(err) = write_res {
                debug!("Failed to format plugin status text: {err}");
                continue;
            }
            if text.0 != *scratch {
                text.0.clone_from(&scratch);
            }
        }
    }
}

const CLAP_MAIN_BTN_WIDTH_PX: f32 = 108.0;
const CLAP_MAIN_BTN_HEIGHT_PX: f32 = 26.0;
const CLAP_MAIN_BTN_MARGIN_PX: f32 = 4.0;
const CLAP_MAIN_BTN_FONT_SIZE_PX: f32 = 11.0;
const CLAP_STATUS_FONT_SIZE_PX: f32 = 10.5;
const CLAP_BTN_BORDER_PX: f32 = 1.0;
const CLAP_BTN_RADIUS_PX: f32 = 3.5;

pub fn spawn_load_button(p: &mut bevy::ecs::hierarchy::ChildSpawnerCommands) {
    p.spawn((
        Button,
        Node {
            width: Val::Px(CLAP_MAIN_BTN_WIDTH_PX),
            height: Val::Px(CLAP_MAIN_BTN_HEIGHT_PX),
            margin: UiRect::all(Val::Px(CLAP_MAIN_BTN_MARGIN_PX)),
            border: UiRect::all(Val::Px(CLAP_BTN_BORDER_PX)),
            border_radius: BorderRadius::all(Val::Px(CLAP_BTN_RADIUS_PX)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(Theme::CHASSIS_KEYCAP),
        BorderColor::from(Theme::CHASSIS_BORDER),
        LoadPluginButton,
        Transform::default(),
        GlobalTransform::default(),
    ))
    .with_children(|btn| {
        btn.spawn((
            Text::new("Load Plugin"),
            TextFont {
                font_size: bevy::text::FontSize::Px(CLAP_MAIN_BTN_FONT_SIZE_PX),
                ..default()
            },
            TextColor(Theme::INK_PRIMARY),
            LoadPluginLabel,
        ));
    });
}

pub fn spawn_status_label(p: &mut bevy::ecs::hierarchy::ChildSpawnerCommands) {
    p.spawn((
        Text::new("No Plugin Loaded"),
        TextFont {
            font_size: bevy::text::FontSize::Px(CLAP_STATUS_FONT_SIZE_PX),
            ..default()
        },
        TextColor(Theme::INK_SECONDARY),
        PluginStatusLabel,
    ));
}

pub fn spawn_open_editor_button(p: &mut bevy::ecs::hierarchy::ChildSpawnerCommands) {
    p.spawn((
        Button,
        Node {
            width: Val::Px(CLAP_MAIN_BTN_WIDTH_PX),
            height: Val::Px(CLAP_MAIN_BTN_HEIGHT_PX),
            margin: UiRect::all(Val::Px(CLAP_MAIN_BTN_MARGIN_PX)),
            border: UiRect::all(Val::Px(CLAP_BTN_BORDER_PX)),
            border_radius: BorderRadius::all(Val::Px(CLAP_BTN_RADIUS_PX)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            display: Display::None,
            ..default()
        },
        BackgroundColor(Theme::CHASSIS_KEYCAP),
        BorderColor::from(Theme::CHASSIS_BORDER),
        OpenEditorButton,
        Transform::default(),
        GlobalTransform::default(),
    ))
    .with_children(|btn| {
        btn.spawn((
            Text::new("Open Editor"),
            TextFont {
                font_size: bevy::text::FontSize::Px(CLAP_MAIN_BTN_FONT_SIZE_PX),
                ..default()
            },
            TextColor(Theme::INK_PRIMARY),
        ));
    });
}

/// Preset button dimensions.
const PRESET_BTN_WIDTH: f32 = 50.0;
const PRESET_AB_BTN_WIDTH: f32 = 40.0;
const PRESET_BTN_HEIGHT: f32 = 22.0;
const PRESET_BTN_FONT_SIZE: f32 = 10.0;
const PRESET_ROW_MARGIN_TOP_PX: f32 = 5.0;
const PRESET_ROW_GAP_PX: f32 = 3.0;

/// Spawns a generic preset button with the given label and component bundle.
fn spawn_preset_button(
    parent: &mut bevy::ecs::hierarchy::ChildSpawnerCommands,
    label: &str,
    width: f32,
    bg_color: Color,
    text_color: Color,
    extra_components: impl Bundle,
) {
    parent
        .spawn((
            Button,
            Node {
                width: Val::Px(width),
                height: Val::Px(PRESET_BTN_HEIGHT),
                border: UiRect::all(Val::Px(CLAP_BTN_BORDER_PX)),
                border_radius: BorderRadius::all(Val::Px(CLAP_BTN_RADIUS_PX)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(bg_color),
            BorderColor::from(Theme::CHASSIS_BORDER),
            extra_components,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new(label),
                TextFont {
                    font_size: bevy::text::FontSize::Px(PRESET_BTN_FONT_SIZE),
                    ..default()
                },
                TextColor(text_color),
            ));
        });
}

pub fn spawn_preset_controls(p: &mut bevy::ecs::hierarchy::ChildSpawnerCommands) {
    let btn_bg = Theme::CHASSIS_KEYCAP;

    p.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            width: Val::Percent(100.0),
            justify_content: JustifyContent::SpaceEvenly,
            align_items: AlignItems::Center,
            column_gap: Val::Px(PRESET_ROW_GAP_PX),
            margin: UiRect::top(Val::Px(PRESET_ROW_MARGIN_TOP_PX)),
            ..default()
        },
        Transform::default(),
        GlobalTransform::default(),
    ))
    .with_children(|row| {
        spawn_preset_button(
            row,
            "Save",
            PRESET_BTN_WIDTH,
            btn_bg,
            Theme::INK_PRIMARY,
            ClapSavePresetButton,
        );
        spawn_preset_button(
            row,
            "Load",
            PRESET_BTN_WIDTH,
            btn_bg,
            Theme::INK_PRIMARY,
            ClapLoadPresetButton,
        );
        spawn_preset_button(
            row,
            "Browse",
            PRESET_BTN_WIDTH,
            btn_bg,
            Theme::INK_PRIMARY,
            ClapBrowsePresetsButton,
        );
        spawn_preset_button(
            row,
            "A/B",
            PRESET_AB_BTN_WIDTH,
            Theme::CHASSIS_KEYCAP_ACTIVE,
            Theme::TEXT_PRIMARY,
            (ClapABToggleButton, ClapActivePreset(true)),
        );
    });
}
