//! User interaction, live search sync, tag filtering, preview playback, and CPU labels for `FileBrowserPanel`.

#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "std"
))]
use std::path::Path;

use bevy::prelude::*;
use vut::Interaction;

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
use super::PluginCpuLabel;
use super::{
    FILE_BROWSER_PANEL_WIDTH, FileBrowserCloseButton, FileBrowserItem, FileBrowserPanel,
    FileBrowserResizeGripIcon, FileBrowserResizeHandle, FileBrowserSearchInput, FileBrowserState,
    FileFavoriteToggleButton, FileTags, FilesToggleButton, ITEM_BG_HOVER, SpawnPluginNode,
    TAG_ACTIVE_BG, TAG_ACTIVE_TEXT, TAG_HOVER_BG, TAG_REST_BG, TagFilterButton,
    clamp_file_browser_screen_width,
    hud_scale::{
        COMPACT_TOP_BAR_OFFSET_PX, TOP_BAR_CLEARANCE_VIEWPORT_WIDTH, TOP_BAR_COLLISION_WIDTH_PX,
        TWO_ROW_TOP_BAR_VIEWPORT_WIDTH,
    },
};
#[cfg(feature = "super-nodes")]
use crate::modules::sampler::LoadSampleFromPath;
use crate::{
    audio::{backend::AudioBackend, graph::AudioGraph},
    core::state::TonaRackState,
};

/// Preview sampler polyphony voice count.
#[cfg(feature = "super-nodes")]
const PREVIEW_SAMPLER_VOICES: usize = 8;

type SelectedSampleTargetsQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static crate::audio::graph::NodeId,
        &'static crate::core::module::ModuleTypeComponent,
    ),
    With<crate::ui::widgets::Selected>,
>;

#[cfg(target_arch = "wasm32")]
type WebUploadBtnQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, Option<&'static mut BackgroundColor>),
    (
        Changed<Interaction>,
        With<super::WebUploadAudioButton>,
        Without<FileBrowserItem>,
        Without<FileFavoriteToggleButton>,
    ),
>;

fn is_sample_receiver_module(name: &str) -> bool {
    matches!(name, "Sampler" | "Granular Sampler" | "Convolution")
}

/// Pending file-browser row tap armed on touch-down and fired strictly on touch-release
/// when the scroll container did not exceed tap slop.
#[derive(Debug, Default)]
pub struct PendingFileBrowserTap {
    pub entry: Option<FileBrowserTapTarget>,
}

/// Owned file/directory target buffered across a touch tap gesture.
#[derive(Debug, Clone)]
pub struct FileBrowserTapTarget {
    pub path: std::path::PathBuf,
    pub is_dir: bool,
}

type FavToggleBtnQuery<'w, 's> = Query<
    'w,
    's,
    (
        Ref<'static, Interaction>,
        &'static FileFavoriteToggleButton,
        Option<&'static mut BackgroundColor>,
    ),
    (With<FileFavoriteToggleButton>, Without<FileBrowserItem>),
>;

type FileBrowserRowInteractionQueries<'w, 's> = (
    SelectedSampleTargetsQuery<'w, 's>,
    Query<'w, 's, &'static crate::ui::widgets::scroll_container::ScrollContainer>,
    FavToggleBtnQuery<'w, 's>,
    Option<Res<'w, Touches>>,
    Local<'s, PendingFileBrowserTap>,
);

type FileBrowserInteractionRes<'w> = (
    Option<Res<'w, crate::ui::theme::WorkspaceThemeMode>>,
    Option<ResMut<'w, TonaRackState>>,
);

type FileBrowserItemQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        &'static FileBrowserItem,
        Option<&'static mut BackgroundColor>,
    ),
    (Changed<Interaction>, Without<FileFavoriteToggleButton>),
>;

/// Handles clicks, touch-scroll-safe tap-on-release, favorite star toggles, and hover feedback
/// on file, sample, and folder entries.
pub fn handle_file_browser_interactions(
    (theme_mode, mut tonarack_state): FileBrowserInteractionRes,
    mut state_query: Query<&mut FileBrowserState>,
    mut item_query: FileBrowserItemQuery,
    (selected_targets, scroll_q, mut fav_btn_q, touches, mut pending_tap): FileBrowserRowInteractionQueries,
    #[cfg(target_arch = "wasm32")] mut upload_btn_q: WebUploadBtnQuery,
    #[cfg(target_arch = "wasm32")] mut load_file_reqs: MessageWriter<
        crate::ui::widgets::file_selector::LoadFileRequest,
    >,
    #[cfg(feature = "super-nodes")] mut load_events: MessageWriter<LoadSampleFromPath>,
    mut spawn_plugin_events: MessageWriter<SpawnPluginNode>,
    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "std"
    ))]
    mut instances: Option<NonSendMut<crate::modules::clap_host::ClapInstances>>,
) {
    let mode = crate::ui::theme::WorkspaceThemeMode::resolve(theme_mode.as_deref());
    let palette = mode.palette();
    let hover_bg = if mode.is_dark() {
        palette.chassis_keycap_hover
    } else {
        ITEM_BG_HOVER
    };

    let mut fav_active = false;
    let mut toggled_fav_path: Option<String> = None;
    for (inter, fav_btn, bg_opt) in &mut fav_btn_q {
        if let Some(mut bg) = bg_opt {
            let target = match *inter {
                Interaction::Hovered | Interaction::Pressed => hover_bg,
                Interaction::None => Color::NONE,
            };
            if bg.0 != target {
                bg.0 = target;
            }
        }
        if matches!(*inter, Interaction::Hovered | Interaction::Pressed) {
            fav_active = true;
        }
        if inter.is_changed() && *inter == Interaction::Pressed && toggled_fav_path.is_none() {
            toggled_fav_path = Some(fav_btn.path.clone());
        }
    }
    if let Some(fav_path) = toggled_fav_path {
        if let Some(st) = tonarack_state.as_deref_mut() {
            if let Some(tags) = st.get_global_mut::<FileTags>() {
                if let Some(pos) = tags.favorites.iter().position(|p| p == &fav_path) {
                    tags.favorites.remove(pos);
                } else {
                    tags.favorites.push(fav_path);
                }
            } else {
                let mut tags = FileTags::default();
                tags.favorites.push(fav_path);
                st.insert_global(Box::new(tags));
            }
        }
        pending_tap.entry = None;
        return;
    }

    #[cfg(target_arch = "wasm32")]
    for (inter, bg_opt) in &mut upload_btn_q {
        if let Some(mut bg) = bg_opt {
            bg.0 = match *inter {
                Interaction::Hovered | Interaction::Pressed => hover_bg,
                Interaction::None => palette.chassis_keycap,
            };
        }
        if *inter == Interaction::Pressed {
            let (requester, param_name) = selected_targets
                .iter()
                .find(|(_, _, mt)| is_sample_receiver_module(&mt.0))
                .map_or(
                    (
                        Entity::PLACEHOLDER,
                        crate::ui::widgets::file_selector::WEB_LIBRARY_AUDIO_PARAM,
                    ),
                    |(ent, _, mt)| {
                        let pname = if mt.0 == "Convolution" {
                            "ir_path"
                        } else {
                            "sample_path"
                        };
                        (ent, pname)
                    },
                );
            load_file_reqs.write(crate::ui::widgets::file_selector::LoadFileRequest {
                requester,
                param_name: Some(param_name.to_string()),
                initial_directory: None,
                extensions: vec!["wav".into(), "mp3".into(), "flac".into(), "ogg".into()],
            });
        }
    }

    let touch_down = touches
        .as_deref()
        .is_some_and(|t| t.iter().next().is_some());
    let touch_released = touches.as_deref().is_some_and(Touches::any_just_released);
    let scroll_swiping = scroll_q
        .iter()
        .any(crate::ui::widgets::scroll_container::ScrollContainer::exceeded_tap_slop);
    if scroll_swiping {
        pending_tap.entry = None;
    }

    let mut activated: Vec<FileBrowserTapTarget> = Vec::new();
    if touch_released && !scroll_swiping {
        if let Some(target) = pending_tap.entry.take() {
            activated.push(target);
        }
    } else if !touch_down {
        pending_tap.entry = None;
    }

    for (interaction, item, bg_opt) in &mut item_query {
        if let Some(mut bg) = bg_opt {
            let target = match *interaction {
                Interaction::Hovered | Interaction::Pressed => hover_bg,
                Interaction::None => Color::NONE,
            };
            if bg.0 != target {
                bg.0 = target;
            }
        }
        if *interaction != Interaction::Pressed || scroll_swiping || fav_active {
            continue;
        }
        let target = FileBrowserTapTarget {
            path: item.path.clone(),
            is_dir: item.is_dir,
        };
        if touch_down {
            pending_tap.entry = Some(target);
        } else {
            activated.push(target);
        }
    }

    if activated.is_empty() {
        return;
    }
    let Ok(mut state) = state_query.single_mut() else {
        return;
    };

    for item in activated {
        if item.is_dir {
            state.current_path.clone_from(&item.path);
            info!("Navigated to: {:?}", state.current_path);
            continue;
        }

        state.selected_item = Some(item.path.clone());
        let path_str = item.path.to_string_lossy().to_string();
        info!("Selected file: {path_str}");

        let is_mem_audio = path_str.starts_with("mem://");
        let ext_opt = item.path.extension();
        let is_audio_ext = ext_opt.is_some_and(|ext| {
            ext.eq_ignore_ascii_case("wav")
                || ext.eq_ignore_ascii_case("mp3")
                || ext.eq_ignore_ascii_case("flac")
                || ext.eq_ignore_ascii_case("ogg")
        });

        if is_mem_audio || is_audio_ext {
            #[cfg(feature = "super-nodes")]
            {
                let mut loaded_into_selected = false;
                for (_, target_nid, mt) in &selected_targets {
                    if is_sample_receiver_module(&mt.0) {
                        load_events.write(LoadSampleFromPath {
                            node_id: *target_nid,
                            path: path_str.clone(),
                            trigger_preview: mt.0 != "Convolution",
                        });
                        loaded_into_selected = true;
                    }
                }
                if !loaded_into_selected {
                    load_events.write(LoadSampleFromPath {
                        node_id: state.preview_node_id,
                        path: path_str,
                        trigger_preview: true,
                    });
                }
            }
        } else if let Some(ext) = ext_opt {
            if ext.eq_ignore_ascii_case("clap")
                || ext.eq_ignore_ascii_case("vst3")
                || ext.eq_ignore_ascii_case("component")
            {
                spawn_plugin_events.write(SpawnPluginNode {
                    path: item.path.clone(),
                });
            } else if ext.eq_ignore_ascii_case("vpreset") {
                #[cfg(all(
                    not(any(target_arch = "wasm32", target_os = "android")),
                    feature = "std"
                ))]
                load_plugin_vpreset(&item.path, state.target_plugin, instances.as_deref_mut());
            }
        }
    }
}

#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "std"
))]
fn load_plugin_vpreset(
    preset_path: &Path,
    target_plugin: Option<Entity>,
    instances: Option<&mut crate::modules::clap_host::ClapInstances>,
) {
    let Some(target_entity) = target_plugin else {
        return;
    };
    let Some(inst) = instances else {
        return;
    };
    let Some(crate::modules::clap_host::components::ClapInstanceData { instance, .. }) =
        inst.map.get_mut(&target_entity)
    else {
        return;
    };
    let Some(state_ext) = instance.access_handler(|h| h.state) else {
        return;
    };
    match std::fs::read(preset_path) {
        Ok(buffer) => {
            let mut handle = instance.plugin_handle();
            let mut cursor = std::io::Cursor::new(&buffer);
            match state_ext.load(&mut handle, &mut cursor) {
                Ok(()) => {
                    info!("Loaded preset from {preset_path:?} into plugin {target_entity:?}");
                }
                Err(e) => {
                    error!("Failed to load preset from {preset_path:?}: {e}");
                }
            }
        }
        Err(err) => {
            warn!("Failed to read preset file {preset_path:?}: {err}");
        }
    }
}

/// Handles spawning CLAP/VST3/AU plugin host nodes selected from the file browser.
#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "std"
))]
pub fn handle_spawn_plugin_events(
    mut events: MessageReader<SpawnPluginNode>,
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut tonarack_state: ResMut<TonaRackState>,
    module_registry: Res<crate::core::module::ModuleRegistry>,
    world_res: Option<Res<crate::ui::editor::GraphWorldEntity>>,
    world_query: Query<Entity, With<crate::ui::editor::GraphEditorWorld>>,
) {
    let parent = world_res
        .as_ref()
        .map(|res| res.0)
        .or_else(|| world_query.iter().next());

    for event in events.read() {
        let format = match event.path.extension() {
            Some(ext) if ext == "vst3" => crate::modules::clap_host::PluginFormat::VST3,
            Some(ext) if ext == "component" => crate::modules::clap_host::PluginFormat::AU,
            _ => crate::modules::clap_host::PluginFormat::CLAP,
        };
        let custom_state = crate::modules::clap_host::ClapHostState {
            plugin_path: Some(event.path.to_string_lossy().to_string()),
            plugin_format: format,
            ..Default::default()
        };

        let new_id = crate::audio::graph::NodeId(uuid::Uuid::new_v4());
        crate::ui::ui_actions::spawn_node_dynamic(
            &mut commands,
            &asset_server,
            &module_registry,
            &mut tonarack_state,
            crate::ui::ui_actions::DynamicNodeParams {
                name: "CLAP Host",
                pos: Vec2::ZERO,
                options: crate::ui::ui_actions::SpawnNodeOptions {
                    parent,
                    id_override: Some(new_id),
                    ..default()
                },
            },
        );

        if let Some(node_data) = tonarack_state.nodes.get_mut(&new_id.0) {
            node_data.state = Box::new(custom_state);
        }
    }
}

type SearchInputChangedQuery<'w, 's> = Query<
    'w,
    's,
    &'static vut::TextInputState,
    (With<FileBrowserSearchInput>, Changed<vut::TextInputState>),
>;

/// Synchronizes `vut::TextInputState` edits from the `FileBrowser` search bar into `FileBrowserState::search_query`.
pub fn sync_file_browser_search_query(
    search_query: SearchInputChangedQuery,
    mut state_query: Query<&mut FileBrowserState>,
) {
    let Ok(input_state) = search_query.single() else {
        return;
    };
    let Ok(mut browser_state) = state_query.single_mut() else {
        return;
    };
    if browser_state.search_query != input_state.value {
        browser_state.search_query.clone_from(&input_state.value);
    }
}

/// Ensures the preview sampler node is spawned and wired to `Output.aux_in` once `Files` opens.
#[cfg(feature = "super-nodes")]
pub fn ensure_preview_node_ready(
    mut state_query: Query<(&Node, &mut FileBrowserState), With<FileBrowserPanel>>,
    backend: Option<Res<AudioBackend>>,
    node_ids: Option<Res<audio_engine::data_model::DefaultVoiceNodeIds>>,
    output_q: Query<&crate::audio::graph::NodeId, With<crate::modules::output::MasterOutputNode>>,
    mut audio_graph: ResMut<AudioGraph>,
    mut tonarack_state: ResMut<TonaRackState>,
) {
    let Ok((panel_node, mut state)) = state_query.single_mut() else {
        return;
    };
    if state.preview_spawned || panel_node.display == Display::None {
        return;
    }
    let Some(backend) = backend else {
        return;
    };
    let output_target = output_q.iter().next().copied().or_else(|| {
        node_ids.and_then(|ids| {
            (ids.output != audio_engine::graph::NodeId::default()).then_some(ids.output.into())
        })
    });
    let Some(out_id) = output_target else {
        return;
    };

    let node_id = state.preview_node_id;
    let sampler_node = Box::new(crate::modules::sampler::SamplerNode {
        bpm_sync: 1.0,
        ..crate::modules::sampler::SamplerNode::new(PREVIEW_SAMPLER_VOICES)
    });
    if let Err(e) = backend
        .command_sender
        .send(crate::audio::backend::AudioCommand::SpawnNode(
            node_id.into(),
            sampler_node,
        ))
    {
        error!("Failed to send SpawnNode command for preview node: {:?}", e);
    }

    crate::ui::ui_actions::spawn_connection(
        &mut audio_graph,
        &mut tonarack_state,
        node_id,
        "out".to_string(),
        out_id,
        "aux_in".to_string(),
    );
    state.preview_spawned = true;
}

type CloseButtonQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (With<FileBrowserCloseButton>, Without<FilesToggleButton>),
>;

type FileBrowserToggleTargets<'w, 's> = (
    Query<'w, 's, &'static mut Node, With<FileBrowserPanel>>,
    Query<'w, 's, &'static mut Visibility, With<crate::ui::widgets::keyboard::VirtualKeyboardRoot>>,
    Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
);

/// Toggles or closes the `FileBrowserPanel` sidebar (`TopPanel` button, header `×` SVG button, `Ctrl+B`, or `Escape`).
pub fn handle_file_browser_toggle(
    theme_mode: Option<Res<crate::ui::theme::WorkspaceThemeMode>>,
    btn_query: Query<&Interaction, (Changed<Interaction>, With<FilesToggleButton>)>,
    mut close_btn_query: CloseButtonQuery,
    keyboard: Option<Res<ButtonInput<KeyCode>>>,
    guard: crate::ui::keybindings::TextInputOrModalGuard,
    mut escape_latch: Option<ResMut<crate::ui::keybindings::EscapeKeyLatch>>,
    (mut panel_query, mut kb_vis_query, windows): FileBrowserToggleTargets,
) {
    let palette = crate::ui::theme::WorkspaceThemeMode::resolve(theme_mode.as_deref()).palette();
    let mut close_pressed = false;
    for (inter, mut bg) in &mut close_btn_query {
        let target = match *inter {
            Interaction::Hovered | Interaction::Pressed => palette.chassis_keycap_hover,
            Interaction::None => palette.chassis_keycap,
        };
        if bg.0 != target {
            bg.0 = target;
        }
        if *inter == Interaction::Pressed {
            close_pressed = true;
        }
    }

    let blocked = guard.is_blocking_shortcuts();
    let ctrl_b_pressed = keyboard.as_ref().is_some_and(|kb| {
        kb.any_pressed([
            KeyCode::ControlLeft,
            KeyCode::ControlRight,
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
        ]) && kb.just_pressed(KeyCode::KeyB)
    });
    let panel_is_open = panel_query.iter().any(|n| n.display != Display::None);
    let shortcut_toggle = ctrl_b_pressed && (!blocked || panel_is_open);
    let pressed = btn_query.iter().any(|i| *i == Interaction::Pressed) || shortcut_toggle;
    let esc_close = !pressed
        && !close_pressed
        && !blocked
        && !escape_latch
            .as_deref()
            .is_some_and(crate::ui::keybindings::EscapeKeyLatch::is_consumed)
        && keyboard
            .as_ref()
            .is_some_and(|kb| kb.just_pressed(KeyCode::Escape));

    if close_pressed {
        for mut node in &mut panel_query {
            if node.display != Display::None {
                node.display = Display::None;
            }
        }
    } else if pressed {
        let is_portrait = windows
            .iter()
            .next()
            .is_some_and(|w| w.width() < TWO_ROW_TOP_BAR_VIEWPORT_WIDTH);
        let mut opened = false;
        for mut node in &mut panel_query {
            node.display = if node.display == Display::None {
                opened = true;
                Display::Flex
            } else {
                Display::None
            };
        }
        if opened && is_portrait {
            for mut kb_vis in &mut kb_vis_query {
                if *kb_vis != Visibility::Hidden {
                    *kb_vis = Visibility::Hidden;
                }
            }
        }
    } else if esc_close {
        let mut closed_any = false;
        for mut node in &mut panel_query {
            if node.display == Display::Flex {
                node.display = Display::None;
                closed_any = true;
            }
        }
        if closed_any && let Some(ref mut latch) = escape_latch {
            latch.consume();
        }
    }
}

/// Double-click window (seconds) resetting `FileBrowserPanel` back to default width.
const RESIZE_DOUBLE_CLICK_SECS: f32 = 0.34;
/// Grab proximity (logical px) around the right border allowing drag initiation right on the edge.
const RESIZE_EDGE_GRAB_MARGIN_PX: f32 = 14.0;

type ResizeHandleQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (
        With<FileBrowserResizeHandle>,
        Without<FileBrowserCloseButton>,
        Without<FileBrowserPanel>,
    ),
>;

type ResizeInputs<'w, 's> = (
    Option<Res<'w, ButtonInput<MouseButton>>>,
    Option<Res<'w, bevy::input::touch::Touches>>,
    Option<Res<'w, Time>>,
    Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
);

/// Local pointer/click tracking for [`handle_file_browser_resize`].
#[derive(Default, Debug)]
pub struct FileBrowserResizeTracker {
    last_click_secs: Option<f32>,
    last_cursor_x: Option<f32>,
}

/// Allows dragging the right border of `FileBrowserPanel` wider/narrower (mouse or touch),
/// or double-clicking the grip handle to reset to [`FILE_BROWSER_PANEL_WIDTH`].
pub fn handle_file_browser_resize(
    theme_mode: Option<Res<crate::ui::theme::WorkspaceThemeMode>>,
    (mouse_opt, touches_opt, time_opt, windows): ResizeInputs,
    mut panel_q: Query<(&Node, &mut FileBrowserState), With<FileBrowserPanel>>,
    mut handle_q: ResizeHandleQuery,
    mut grip_icon_q: Query<
        &mut crate::ui::widgets::svg_icons::SvgIcon,
        With<FileBrowserResizeGripIcon>,
    >,
    mut tracker: Local<FileBrowserResizeTracker>,
) {
    let Ok((panel_node, mut fb_state)) = panel_q.single_mut() else {
        return;
    };
    if panel_node.display == Display::None {
        if fb_state.is_resizing {
            fb_state.is_resizing = false;
        }
        tracker.last_cursor_x = None;
        return;
    }
    let Some(window) = windows.iter().next() else {
        return;
    };
    let viewport_w = window.width().max(1.0);
    if viewport_w < TWO_ROW_TOP_BAR_VIEWPORT_WIDTH {
        if fb_state.is_resizing {
            fb_state.is_resizing = false;
        }
        tracker.last_cursor_x = None;
        return;
    }
    let current_w = clamp_file_browser_screen_width(fb_state.desired_width_px, viewport_w);
    let panel_top_y = if viewport_w < TOP_BAR_CLEARANCE_VIEWPORT_WIDTH
        || (current_w + TOP_BAR_COLLISION_WIDTH_PX) > viewport_w
    {
        COMPACT_TOP_BAR_OFFSET_PX
    } else {
        0.0
    };

    let mouse_just_pressed = mouse_opt
        .as_deref()
        .is_some_and(|m| m.just_pressed(MouseButton::Left));
    let mouse_held = mouse_opt
        .as_deref()
        .is_some_and(|m| m.pressed(MouseButton::Left));
    let touch_active_x = touches_opt
        .as_deref()
        .and_then(|t| t.iter().next().map(|touch| touch.position().x));
    let touch_just_pressed_pos = touches_opt.as_deref().and_then(|t| {
        t.iter_just_pressed()
            .next()
            .map(bevy::input::touch::Touch::position)
    });
    let cursor_pos = window.cursor_position();
    let cursor_x = cursor_pos.map(|p| p.x);
    let cursor_in_panel_y = cursor_pos.is_some_and(|p| p.y >= panel_top_y);
    let prev_x = tracker.last_cursor_x;
    tracker.last_cursor_x = cursor_x;

    let handle_hovered = handle_q
        .iter()
        .any(|(i, _)| matches!(*i, Interaction::Hovered | Interaction::Pressed));
    let handle_pressed = handle_q
        .iter()
        .any(|(i, _)| matches!(*i, Interaction::Pressed));
    let near_edge_now = cursor_in_panel_y
        && cursor_x.is_some_and(|x| (x - current_w).abs() <= RESIZE_EDGE_GRAB_MARGIN_PX);
    let near_edge_prev = cursor_in_panel_y
        && prev_x.is_some_and(|x| (x - current_w).abs() <= RESIZE_EDGE_GRAB_MARGIN_PX);

    let started_mouse = (mouse_just_pressed && (handle_hovered || near_edge_now || near_edge_prev))
        || (handle_pressed && !fb_state.is_resizing);
    let started_touch = touch_just_pressed_pos.is_some_and(|pos| {
        pos.y >= panel_top_y && (pos.x - current_w).abs() <= RESIZE_EDGE_GRAB_MARGIN_PX * 1.5
    });

    if started_mouse || started_touch {
        if let Some(time) = time_opt.as_deref() {
            let now = time.elapsed_secs();
            if started_mouse
                && mouse_just_pressed
                && tracker
                    .last_click_secs
                    .is_some_and(|prev| (now - prev) <= RESIZE_DOUBLE_CLICK_SECS)
            {
                fb_state.desired_width_px = FILE_BROWSER_PANEL_WIDTH;
                fb_state.is_resizing = false;
                tracker.last_click_secs = None;
                return;
            }
            if mouse_just_pressed {
                tracker.last_click_secs = Some(now);
            }
        }
        fb_state.is_resizing = true;
    }

    if fb_state.is_resizing {
        if mouse_held && let Some(x) = cursor_x {
            let next_w = clamp_file_browser_screen_width(x, viewport_w);
            if (fb_state.desired_width_px - next_w).abs() > 0.25 {
                fb_state.desired_width_px = next_w;
            }
        } else if let Some(x) = touch_active_x {
            let next_w = clamp_file_browser_screen_width(x, viewport_w);
            if (fb_state.desired_width_px - next_w).abs() > 0.25 {
                fb_state.desired_width_px = next_w;
            }
        } else {
            fb_state.is_resizing = false;
        }
    }

    let dark = crate::ui::theme::WorkspaceThemeMode::resolve(theme_mode.as_deref()).is_dark();
    let active_tint = if fb_state.is_resizing {
        if dark {
            Color::srgba(0.65, 0.72, 0.85, 0.22)
        } else {
            Color::srgba(0.20, 0.23, 0.30, 0.16)
        }
    } else if handle_hovered {
        if dark {
            Color::srgba(0.55, 0.62, 0.74, 0.12)
        } else {
            Color::srgba(0.20, 0.23, 0.30, 0.08)
        }
    } else {
        Color::NONE
    };
    for (_, mut bg) in &mut handle_q {
        if bg.0 != active_tint {
            bg.0 = active_tint;
        }
    }
    let grip_color = if fb_state.is_resizing {
        crate::ui::theme::Theme::ACCENT_PRIMARY
    } else if handle_hovered {
        if dark {
            Color::srgba(0.84, 0.88, 0.94, 0.90)
        } else {
            Color::srgba(0.22, 0.25, 0.30, 0.85)
        }
    } else if dark {
        Color::srgba(0.54, 0.59, 0.68, 0.45)
    } else {
        Color::srgba(0.36, 0.39, 0.45, 0.42)
    };
    for mut icon in &mut grip_icon_q {
        if icon.color != grip_color {
            icon.color = grip_color;
        }
    }
}

type TagButtonDirtyQuery<'w, 's> = Query<
    'w,
    's,
    (),
    (
        Or<(Changed<Interaction>, Added<TagFilterButton>)>,
        With<TagFilterButton>,
    ),
>;

/// Handles clicks and borderless active/monochrome styling on tag filter buttons.
pub fn handle_tag_filter_clicks(
    theme_mode: Option<Res<crate::ui::theme::WorkspaceThemeMode>>,
    mut state_query: Query<&mut FileBrowserState>,
    changed_q: TagButtonDirtyQuery,
    mut tag_query: Query<(
        &Interaction,
        &TagFilterButton,
        &mut BackgroundColor,
        &Children,
    )>,
    mut text_color_q: Query<&mut TextColor>,
) {
    let theme_switched = theme_mode.as_ref().is_some_and(DetectChanges::is_changed);
    if !theme_switched && changed_q.is_empty() {
        return;
    }
    let Ok(mut state) = state_query.single_mut() else {
        return;
    };
    let mode = crate::ui::theme::WorkspaceThemeMode::resolve(theme_mode.as_deref());
    let palette = mode.palette();
    let (active_bg, active_text, hover_bg) = if mode.is_dark() {
        (
            palette.chassis_keycap_active,
            palette.chassis_keycap_active_text,
            palette.chassis_keycap_hover,
        )
    } else {
        (TAG_ACTIVE_BG, TAG_ACTIVE_TEXT, TAG_HOVER_BG)
    };

    for (interaction, btn, _, _) in &tag_query {
        if *interaction == Interaction::Pressed {
            if state.active_tag != btn.tag || state.show_favorites != btn.is_favorites {
                state.active_tag.clone_from(&btn.tag);
                state.show_favorites = btn.is_favorites;
            }
            break;
        }
    }

    for (interaction, btn, mut bg, children) in &mut tag_query {
        let is_active = btn.is_favorites == state.show_favorites && btn.tag == state.active_tag;
        let is_hovered = *interaction == Interaction::Hovered;
        let target_bg = if is_active {
            active_bg
        } else if is_hovered {
            hover_bg
        } else {
            TAG_REST_BG
        };
        if bg.0 != target_bg {
            bg.0 = target_bg;
        }
        let target_text = if is_active {
            active_text
        } else if is_hovered {
            palette.ink_primary
        } else {
            palette.ink_secondary
        };
        for child in children.iter() {
            if let Ok(mut tc) = text_color_q.get_mut(child)
                && tc.0 != target_text
            {
                tc.0 = target_text;
            }
        }
    }
}

#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "std"
))]
fn write_cpu_text_if_changed(text: &mut Mut<'_, Text>, cpu_usage: f32) {
    const ZERO_CPU_EPS: f32 = 0.05;
    if cpu_usage.abs() < ZERO_CPU_EPS {
        if text.0 != "0.0% CPU" {
            text.0 = "0.0% CPU".to_string();
        }
        return;
    }
    let formatted = format!("{cpu_usage:.1}% CPU");
    if text.0 != formatted {
        text.0 = formatted;
    }
}

/// Updates plugin CPU labels in the file browser only when displayed percentage changes.
#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "std"
))]
pub fn update_plugin_cpu_labels(
    mut q_labels: Query<(&PluginCpuLabel, &mut Text)>,
    q_running_plugins: Query<(
        &crate::modules::clap_host::ClapHostState,
        &crate::modules::clap_host::ClapCpuUsage,
    )>,
) {
    if q_labels.is_empty() {
        return;
    }
    for (label, mut text) in &mut q_labels {
        let mut cpu_usage = 0.0;
        for (host_state, cpu_stats) in &q_running_plugins {
            if let Some(p) = &host_state.plugin_path
                && Path::new(p) == label.plugin_path.as_path()
            {
                cpu_usage = f32::from_bits(cpu_stats.0.load(std::sync::atomic::Ordering::Relaxed));
                break;
            }
        }
        write_cpu_text_if_changed(&mut text, cpu_usage);
    }
}

/// Updates plugin CPU labels in the plugin manager widget only when displayed percentage changes.
#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "std"
))]
pub fn update_plugin_manager_cpu_labels(
    mut q_labels: Query<(
        &vut_audio::widgets::plugin_manager::PluginCpuLabel,
        &mut Text,
    )>,
    q_running_plugins: Query<(
        &crate::modules::clap_host::ClapHostState,
        &crate::modules::clap_host::ClapCpuUsage,
    )>,
) {
    if q_labels.is_empty() {
        return;
    }
    for (label, mut text) in &mut q_labels {
        let mut cpu_usage = 0.0;
        for (host_state, cpu_stats) in &q_running_plugins {
            if host_state.plugin_path.as_deref() == Some(label.0.as_str()) {
                cpu_usage = f32::from_bits(cpu_stats.0.load(std::sync::atomic::Ordering::Relaxed));
                break;
            }
        }
        write_cpu_text_if_changed(&mut text, cpu_usage);
    }
}
