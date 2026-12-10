//! Clean borderless, zoom-invariant File & Plugin Browser sidebar.

pub mod hud_scale;
mod interactions;
mod populate;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use bevy::prelude::*;
pub use hud_scale::{
    FileBrowserBaseFont, FileBrowserBaseNode, FileBrowserHudScaleState,
    clamp_file_browser_screen_width, effective_file_browser_screen_width,
    sync_file_browser_hud_scale,
};
use hud_scale::{fb_font, fb_node};
#[cfg(feature = "super-nodes")]
pub use interactions::ensure_preview_node_ready;
pub use interactions::{
    FileBrowserResizeTracker, handle_file_browser_interactions, handle_file_browser_resize,
    handle_file_browser_toggle, handle_tag_filter_clicks, sync_file_browser_search_query,
};
#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "std"
))]
pub use interactions::{
    handle_spawn_plugin_events, update_plugin_cpu_labels, update_plugin_manager_cpu_labels,
};
pub use populate::populate_file_browser;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use vut::{Button, Widget};

#[cfg(feature = "super-nodes")]
use crate::modules::sampler::SamplerWaveformCache;
use crate::{
    audio::graph::NodeId,
    ui::{
        theme::Theme,
        widgets::scroll_container::{ScrollContainer, ScrollThumb},
    },
};

/// Baseline screen-space width of the File Browser sidebar.
pub const FILE_BROWSER_PANEL_WIDTH: f32 = 300.0;
/// Minimum user-resizable width of the File Browser sidebar (logical px).
pub const FILE_BROWSER_MIN_WIDTH_PX: f32 = 210.0;
/// Maximum user-resizable width of the File Browser sidebar (logical px).
pub const FILE_BROWSER_MAX_WIDTH_PX: f32 = 520.0;
/// Screen width of the draggable right-edge resize sash inside `FileBrowserPanel`.
pub(super) const RESIZE_HANDLE_WIDTH_PX: f32 = 14.0;
const CLOSE_BUTTON_SIZE_PX: f32 = 30.0;
const CLOSE_BUTTON_RADIUS_PX: f32 = 5.0;
const CLOSE_ICON_SIZE_PX: f32 = 13.0;
const HEADER_FOLDER_ICON_SIZE_PX: f32 = 15.0;
const SEARCH_ICON_SIZE_PX: f32 = 13.5;
const RESIZE_GRIP_ICON_SIZE_PX: f32 = 15.0;
#[cfg(target_arch = "wasm32")]
pub(super) const UPLOAD_ICON_SIZE_PX: f32 = 14.0;
#[cfg(target_arch = "wasm32")]
pub(super) const ROW_WAVE_ICON_SIZE_PX: f32 = 12.0;
const HEADER_HEIGHT: f32 = 44.0;
const SEARCH_BAR_HEIGHT: f32 = 38.0;
pub(super) const ITEM_HEIGHT: f32 = 30.0;
pub(super) const ITEM_RADIUS: f32 = 5.0;
pub(super) const PANEL_PADDING: f32 = 8.0;
const HEADER_FONT_SIZE: f32 = 16.0;
pub(super) const ITEM_FONT_SIZE: f32 = 13.0;
pub(super) const SMALL_FONT_SIZE: f32 = 12.0;
pub(super) const TAG_FONT_SIZE: f32 = 10.8;
const TAG_PILL_FONT_SIZE: f32 = 10.5;
const TAG_BUTTON_PAD_X: f32 = 5.5;
const TAG_BUTTON_PAD_Y: f32 = 5.0;
const TAG_BUTTON_GAP: f32 = 3.0;
const TAG_BUTTON_RADIUS: f32 = 6.0;
const PANEL_Z_INDEX: i32 = 100;
const PANEL_BORDER_PX: f32 = 1.5;
/// Default duration for drag-and-drop audio clips in beats.
#[cfg(not(target_arch = "wasm32"))]
pub(super) const DEFAULT_CLIP_DURATION_BEATS: f64 = 4.0;

const PANEL_BG: Color = Theme::CHASSIS_ALUMINUM;
const PANEL_HAIRLINE: Color = Theme::CHASSIS_BORDER;
const HEADER_BG: Color = Theme::CHASSIS_HEADER;
const SEARCH_BG: Color = Color::NONE;
const PATH_DISPLAY_BG: Color = Color::NONE;
pub(super) const TAG_REST_BG: Color = Color::NONE;
pub(super) const TAG_HOVER_BG: Color = Theme::CHASSIS_KEYCAP_HOVER;
pub(super) const TAG_ACTIVE_BG: Color = Theme::CHASSIS_KEYCAP_ACTIVE;
pub(super) const TAG_ACTIVE_TEXT: Color = Color::WHITE;
pub(super) const ITEM_BG_HOVER: Color = Theme::CHASSIS_KEYCAP_HOVER;
#[cfg(not(target_arch = "wasm32"))]
pub(super) const SECONDARY_TEXT_COLOR: Color = Theme::INK_SECONDARY;
pub(super) const DIM_TEXT_COLOR: Color = Theme::INK_MUTED;
#[cfg(not(target_arch = "wasm32"))]
pub(super) const STATUS_TEXT_COLOR: Color = Theme::TE_GREEN;
const SCROLL_THUMB_COLOR: Color = Color::srgba(0.30, 0.33, 0.38, 0.38);

/// Component marking the File Browser Panel.
#[derive(Component, Debug)]
pub struct FileBrowserPanel;

/// Component marking the content container of the file browser.
#[derive(Component, Debug)]
pub struct FileBrowserContent;

/// Marker component for the current directory path text line.
#[derive(Component, Debug)]
pub struct FileBrowserPathText;

/// Marker for the top-bar button that toggles the `FileBrowserPanel` sidebar open or closed.
#[derive(Component, Debug, Default)]
pub struct FilesToggleButton;

/// Event requesting a plugin node spawn for a selected plugin path.
#[derive(Event, Debug)]
pub struct SpawnPluginNode {
    pub path: PathBuf,
}
impl Message for SpawnPluginNode {}

/// Component for individual items in the file browser.
#[derive(Component, Debug)]
pub struct FileBrowserItem {
    /// The path to the file or directory.
    pub path: PathBuf,
    /// Whether this item is a directory.
    pub is_dir: bool,
}

/// Component for Plugin CPU Labels in the file browser.
#[derive(Component, Debug)]
pub struct PluginCpuLabel {
    pub plugin_path: PathBuf,
}

/// Tag and Search data for files.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct FileTags {
    /// Map of file paths to tags.
    pub tags: HashMap<String, Vec<String>>,
    /// List of favorite file paths.
    pub favorites: Vec<String>,
    /// List of recent file paths.
    pub recent: Vec<String>,
}

crate::impl_node_state!(FileTags, "FileTags");

/// State for the File Browser.
#[derive(Component, Debug)]
pub struct FileBrowserState {
    /// Current directory being viewed.
    pub current_path: PathBuf,
    /// Selected item path.
    pub selected_item: Option<PathBuf>,
    /// Node ID for the preview player.
    pub preview_node_id: NodeId,
    /// Whether the preview node has been spawned in the engine.
    pub preview_spawned: bool,
    /// Current search query.
    pub search_query: String,
    /// Currently active tag filter.
    pub active_tag: Option<String>,
    /// Show only favorites.
    pub show_favorites: bool,
    /// Target plugin entity for loading presets.
    pub target_plugin: Option<Entity>,
    /// User-chosen sidebar width in logical pixels (`FILE_BROWSER_MIN_WIDTH_PX..=FILE_BROWSER_MAX_WIDTH_PX`).
    pub desired_width_px: f32,
    /// `true` while dragging [`FileBrowserResizeHandle`] to resize the sidebar.
    pub is_resizing: bool,
}

/// Marker component for the close button (`×` SVG icon) in the `FileBrowserPanel` header.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct FileBrowserCloseButton;

/// Marker component for the draggable right-edge resize sash of `FileBrowserPanel`.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct FileBrowserResizeHandle;

/// Marker component for the resize grip icon centered inside [`FileBrowserResizeHandle`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct FileBrowserResizeGripIcon;

/// Component for Tag Filter Buttons.
#[derive(Component, Debug)]
pub struct TagFilterButton {
    pub tag: Option<String>,
    pub is_favorites: bool,
}

/// Marker component for the `FileBrowser` search `vut::TextInput` widget.
#[derive(Component, Debug, Default)]
pub struct FileBrowserSearchInput;

/// Marker component for the hidden `FileBrowser` audio preview entity so preset loads preserve it.
#[derive(Component, Debug, Default)]
pub struct PreviewAudioNode;

/// Marker component for the `+ Upload Audio...` button in the Web `Files` browser.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct WebUploadAudioButton;

/// Inline favorite star toggle (`☆` / `★`) on sample rows inside `FileBrowserPanel`.
#[derive(Component, Debug, Clone)]
pub struct FileFavoriteToggleButton {
    pub path: String,
}

fn spawn_header(panel: &mut ChildSpawnerCommands, font: &Handle<Font>) {
    panel
        .spawn((
            fb_node(Node {
                width: Val::Percent(100.0),
                height: Val::Px(HEADER_HEIGHT),
                padding: UiRect::new(Val::Px(10.0), Val::Px(14.0), Val::Px(0.0), Val::Px(0.0)),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            }),
            BackgroundColor(HEADER_BG),
        ))
        .with_children(|header| {
            header
                .spawn((fb_node(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(7.0),
                    ..default()
                }),))
                .with_children(|title_row| {
                    let folder_icon = crate::ui::widgets::svg_icons::spawn_svg_icon(
                        title_row,
                        crate::ui::widgets::svg_icons::SvgIconKind::FolderFiles,
                        HEADER_FOLDER_ICON_SIZE_PX,
                        Theme::INK_SECONDARY,
                    );
                    title_row
                        .commands()
                        .entity(folder_icon)
                        .insert(FileBrowserBaseNode(Node {
                            width: Val::Px(HEADER_FOLDER_ICON_SIZE_PX),
                            height: Val::Px(HEADER_FOLDER_ICON_SIZE_PX),
                            flex_shrink: 0.0,
                            ..default()
                        }));
                    title_row.spawn((
                        Text::new("Files"),
                        fb_font(font, HEADER_FONT_SIZE),
                        TextColor(Theme::INK_PRIMARY),
                    ));
                });

            header
                .spawn((
                    Button,
                    FileBrowserCloseButton,
                    fb_node(Node {
                        width: Val::Px(CLOSE_BUTTON_SIZE_PX),
                        height: Val::Px(CLOSE_BUTTON_SIZE_PX),
                        border_radius: BorderRadius::all(Val::Px(CLOSE_BUTTON_RADIUS_PX)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        flex_shrink: 0.0,
                        ..default()
                    }),
                    BackgroundColor(Theme::CHASSIS_KEYCAP),
                    crate::ui::theme::FixedThemeSurface,
                    vut::Interaction::None,
                ))
                .with_children(|btn| {
                    let close_icon = crate::ui::widgets::svg_icons::spawn_svg_icon(
                        btn,
                        crate::ui::widgets::svg_icons::SvgIconKind::CloseX,
                        CLOSE_ICON_SIZE_PX,
                        Theme::INK_SECONDARY,
                    );
                    btn.commands()
                        .entity(close_icon)
                        .insert(FileBrowserBaseNode(Node {
                            width: Val::Px(CLOSE_ICON_SIZE_PX),
                            height: Val::Px(CLOSE_ICON_SIZE_PX),
                            flex_shrink: 0.0,
                            ..default()
                        }));
                });
        });
}

fn spawn_search_bar(panel: &mut ChildSpawnerCommands) {
    panel
        .spawn((
            fb_node(Node {
                width: Val::Percent(100.0),
                height: Val::Px(SEARCH_BAR_HEIGHT),
                padding: UiRect::axes(Val::Px(PANEL_PADDING), Val::Px(4.0)),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                ..default()
            }),
            Transform::default(),
            GlobalTransform::default(),
            BackgroundColor(SEARCH_BG),
        ))
        .with_children(|search| {
            let glass = crate::ui::widgets::svg_icons::spawn_svg_icon(
                search,
                crate::ui::widgets::svg_icons::SvgIconKind::SearchGlass,
                SEARCH_ICON_SIZE_PX,
                Theme::INK_MUTED,
            );
            search
                .commands()
                .entity(glass)
                .insert(FileBrowserBaseNode(Node {
                    width: Val::Px(SEARCH_ICON_SIZE_PX),
                    height: Val::Px(SEARCH_ICON_SIZE_PX),
                    flex_shrink: 0.0,
                    ..default()
                }));
            let input_entity = vut::widgets::text_input::TextInput::new()
                .placeholder("Search samples...")
                .spawn(search, &vut::environment::VutEnvironment::default());
            search
                .commands()
                .entity(input_entity)
                .insert(FileBrowserSearchInput)
                .entry::<Node>()
                .and_modify(|mut n| {
                    n.width = Val::Auto;
                    n.flex_grow = 1.0;
                    n.flex_shrink = 1.0;
                    n.min_width = Val::Px(0.0);
                });
        });
}

fn spawn_tag_buttons(panel: &mut ChildSpawnerCommands, font: &Handle<Font>) {
    panel
        .spawn((
            fb_node(Node {
                width: Val::Percent(100.0),
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                column_gap: Val::Px(TAG_BUTTON_GAP),
                row_gap: Val::Px(TAG_BUTTON_GAP),
                padding: UiRect::axes(Val::Px(PANEL_PADDING), Val::Px(6.0)),
                ..default()
            }),
            BackgroundColor(Color::NONE),
        ))
        .with_children(|tags_panel| {
            let tags = [
                ("All", None, false, true),
                ("Favs", None, true, false),
                ("Drums", Some("Drums"), false, false),
                ("Synth", Some("Synth"), false, false),
                ("FX", Some("FX"), false, false),
                ("Vocal", Some("Vocal"), false, false),
                ("Loops", Some("Loops"), false, false),
            ];
            for (label, tag, is_favorites, is_initial_active) in tags {
                spawn_single_tag_button(
                    tags_panel,
                    font,
                    label,
                    tag.map(str::to_string),
                    is_favorites,
                    is_initial_active,
                );
            }
        });
}

fn spawn_single_tag_button(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    label: &str,
    tag: Option<String>,
    is_favorites: bool,
    is_active: bool,
) {
    parent
        .spawn((
            Button,
            fb_node(Node {
                padding: UiRect::axes(Val::Px(TAG_BUTTON_PAD_X), Val::Px(TAG_BUTTON_PAD_Y)),
                border_radius: BorderRadius::all(Val::Px(TAG_BUTTON_RADIUS)),
                flex_shrink: 0.0,
                ..default()
            }),
            BackgroundColor(if is_active {
                TAG_ACTIVE_BG
            } else {
                TAG_REST_BG
            }),
            crate::ui::theme::FixedThemeSurface,
            TagFilterButton { tag, is_favorites },
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new(label),
                TextLayout::no_wrap(),
                fb_font(font, TAG_PILL_FONT_SIZE),
                TextColor(if is_active {
                    TAG_ACTIVE_TEXT
                } else {
                    Theme::INK_SECONDARY
                }),
                crate::ui::theme::FixedThemeSurface,
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));
        });
}

fn spawn_path_display(
    panel: &mut ChildSpawnerCommands,
    font_mono: &Handle<Font>,
    initial_path: &Path,
) {
    panel
        .spawn((
            fb_node(Node {
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(PANEL_PADDING + 2.0), Val::Px(4.0)),
                ..default()
            }),
            BackgroundColor(PATH_DISPLAY_BG),
        ))
        .with_children(|p| {
            p.spawn((
                Text::new(initial_path.to_string_lossy()),
                TextLayout::no_wrap(),
                fb_font(font_mono, TAG_FONT_SIZE),
                TextColor(DIM_TEXT_COLOR),
                FileBrowserPathText,
            ));
        });
}

fn spawn_scrollable_content(panel: &mut ChildSpawnerCommands) {
    panel
        .spawn((
            fb_node(Node {
                width: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                flex_basis: Val::Px(0.0),
                flex_grow: 1.0,
                flex_shrink: 1.0,
                overflow: Overflow::clip_y(),
                flex_direction: FlexDirection::Column,
                ..default()
            }),
            ScrollContainer::default(),
            bevy::ui::RelativeCursorPosition::default(),
        ))
        .with_children(|scroll| {
            scroll.spawn((
                fb_node(Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(PANEL_PADDING)),
                    ..default()
                }),
                FileBrowserContent,
            ));
            scroll.spawn((
                fb_node(Node {
                    position_type: PositionType::Absolute,
                    right: Val::Px(2.0),
                    top: Val::Px(4.0),
                    width: Val::Px(3.0),
                    height: Val::Px(36.0),
                    border_radius: BorderRadius::all(Val::Px(2.0)),
                    ..default()
                }),
                BackgroundColor(SCROLL_THUMB_COLOR),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                ScrollThumb,
            ));
        });
}

fn spawn_resize_handle(panel: &mut ChildSpawnerCommands) {
    panel
        .spawn((
            Button,
            FileBrowserResizeHandle,
            fb_node(Node {
                position_type: PositionType::Absolute,
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(RESIZE_HANDLE_WIDTH_PX),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            }),
            BackgroundColor(Color::NONE),
            crate::ui::theme::FixedThemeSurface,
            vut::Interaction::None,
            ZIndex(20),
        ))
        .with_children(|handle| {
            let grip = crate::ui::widgets::svg_icons::spawn_svg_icon(
                handle,
                crate::ui::widgets::svg_icons::SvgIconKind::GripVertical,
                RESIZE_GRIP_ICON_SIZE_PX,
                Color::srgba(0.45, 0.49, 0.56, 0.45),
            );
            handle.commands().entity(grip).insert((
                FileBrowserResizeGripIcon,
                crate::ui::theme::FixedThemeSurface,
                FileBrowserBaseNode(Node {
                    width: Val::Px(RESIZE_GRIP_ICON_SIZE_PX),
                    height: Val::Px(RESIZE_GRIP_ICON_SIZE_PX),
                    flex_shrink: 0.0,
                    ..default()
                }),
            ));
        });
}

/// Spawns the File Browser sidebar panel (initially hidden via `Display::None`).
pub fn spawn_file_browser(mut commands: Commands, asset_server: Res<AssetServer>) {
    let font_main = asset_server.load(Theme::font_main());
    let font_mono = asset_server.load(Theme::font_mono());
    let initial_path = std::env::var_os(crate::ui::android_ux::USER_SAMPLES_DIR_ENV)
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from("assets/audio"), PathBuf::from);
    let preview_node_id = NodeId(Uuid::new_v4());

    commands
        .spawn((
            fb_node(Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(FILE_BROWSER_PANEL_WIDTH),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                border: UiRect::right(Val::Px(PANEL_BORDER_PX)),
                display: Display::None,
                ..default()
            }),
            BackgroundColor(PANEL_BG),
            BorderColor::from(PANEL_HAIRLINE),
            bevy::ui::FocusPolicy::Block,
            Transform::default(),
            GlobalTransform::default(),
            FileBrowserPanel,
            bevy::camera::visibility::RenderLayers::layer(1),
            FileBrowserState {
                current_path: initial_path.clone(),
                selected_item: None,
                preview_node_id,
                preview_spawned: false,
                search_query: String::new(),
                active_tag: None,
                show_favorites: false,
                target_plugin: None,
                desired_width_px: FILE_BROWSER_PANEL_WIDTH,
                is_resizing: false,
            },
            GlobalZIndex(PANEL_Z_INDEX),
        ))
        .with_children(|panel| {
            spawn_header(panel, &font_main);
            spawn_search_bar(panel);
            spawn_tag_buttons(panel, &font_main);
            spawn_path_display(panel, &font_mono, &initial_path);
            spawn_scrollable_content(panel);
            spawn_resize_handle(panel);
        });

    #[cfg(feature = "super-nodes")]
    commands.spawn((
        crate::audio::graph::AudioNode,
        PreviewAudioNode,
        preview_node_id,
        SamplerWaveformCache::default(),
    ));
    #[cfg(not(feature = "super-nodes"))]
    commands.spawn((
        crate::audio::graph::AudioNode,
        PreviewAudioNode,
        preview_node_id,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_file_browser_spawns_preview_audio_node_and_syncs_search_input() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Font>()
            .add_systems(Startup, spawn_file_browser)
            .add_systems(Update, sync_file_browser_search_query);

        app.update();

        let preview_count = app
            .world_mut()
            .query_filtered::<Entity, (With<crate::audio::graph::AudioNode>, With<PreviewAudioNode>)>()
            .iter(app.world())
            .count();
        assert_eq!(
            preview_count, 1,
            "spawn_file_browser must tag its preview audio entity with PreviewAudioNode"
        );

        let search_entity = app
            .world_mut()
            .query_filtered::<Entity, With<FileBrowserSearchInput>>()
            .single(app.world())
            .expect("FileBrowser search bar must be tagged with FileBrowserSearchInput");
        app.world_mut()
            .get_mut::<vut::TextInputState>(search_entity)
            .expect("FileBrowserSearchInput must carry vut::TextInputState")
            .value = "kick".to_string();

        app.update();

        let state = app
            .world_mut()
            .query::<&FileBrowserState>()
            .single(app.world())
            .expect("FileBrowserState must exist");
        assert_eq!(
            state.search_query, "kick",
            "sync_file_browser_search_query must propagate TextInputState::value into FileBrowserState"
        );
    }

    #[test]
    fn test_file_browser_width_clamp_and_portrait_docking() {
        assert!(
            (clamp_file_browser_screen_width(120.0, 1600.0) - FILE_BROWSER_MIN_WIDTH_PX).abs()
                < 0.01
        );
        assert!(
            (clamp_file_browser_screen_width(900.0, 1600.0) - FILE_BROWSER_MAX_WIDTH_PX).abs()
                < 0.01
        );
        assert!((clamp_file_browser_screen_width(440.0, 1600.0) - 440.0).abs() < 0.01);
        // On a 412 px portrait phone, panel leaves a 52 px canvas sliver on the right.
        assert!((clamp_file_browser_screen_width(500.0, 412.0) - 360.0).abs() < 0.01);

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Font>()
            .insert_resource(UiScale(1.0))
            .add_systems(Startup, spawn_file_browser)
            .add_systems(Update, sync_file_browser_hud_scale);
        app.world_mut().spawn((
            Window {
                resolution: (412u32, 892u32).into(),
                ..default()
            },
            bevy::window::PrimaryWindow,
        ));
        app.update();

        let close_count = app
            .world_mut()
            .query_filtered::<Entity, With<FileBrowserCloseButton>>()
            .iter(app.world())
            .count();
        let resize_count = app
            .world_mut()
            .query_filtered::<Entity, With<FileBrowserResizeHandle>>()
            .iter(app.world())
            .count();
        assert_eq!(close_count, 1, "Files sidebar must spawn a close button");
        assert_eq!(
            resize_count, 1,
            "Files sidebar must spawn a right-edge resize handle"
        );

        let panel_entity = app
            .world_mut()
            .query_filtered::<Entity, With<FileBrowserPanel>>()
            .single(app.world())
            .expect("FileBrowserPanel must exist");
        app.world_mut()
            .get_mut::<Node>(panel_entity)
            .expect("panel Node")
            .display = Display::Flex;
        app.update();

        let panel_node = app.world().get::<Node>(panel_entity).expect("panel Node");
        assert_eq!(
            panel_node.top,
            Val::Px(hud_scale::PORTRAIT_TOP_BAR_OFFSET_PX),
            "portrait viewport must dock Files sidebar beneath 2-row touch TopPanel"
        );
        assert_eq!(panel_node.bottom, Val::Px(8.0));
        assert_eq!(panel_node.left, Val::Px(8.0));
    }
}
