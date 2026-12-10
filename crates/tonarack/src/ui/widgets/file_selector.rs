#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::path::PathBuf;

use bevy::{prelude::*, window::PrimaryWindow};
#[cfg(not(target_arch = "wasm32"))]
use vut::{Button, Interaction};

use crate::ui::library_browser::scaled_node_px;
#[cfg(not(target_arch = "wasm32"))]
use crate::ui::{
    theme::Theme,
    widgets::scroll_container::{ScrollContainer, ScrollThumb},
};

/// Event requesting the File Selector modal.
#[derive(Event, Debug, Clone)]
pub struct LoadFileRequest {
    /// The entity requesting the file.
    pub requester: Entity,
    /// Optional parameter name to update on the requester.
    pub param_name: Option<String>,
    /// Allowed file extensions.
    pub extensions: Vec<String>,
    /// Initial directory to show.
    pub initial_directory: Option<PathBuf>,
}

impl Message for LoadFileRequest {}

/// Event emitted when a file is selected.
#[derive(Event, Debug, Clone)]
pub struct FileSelected {
    /// The entity that requested the file.
    pub requester: Entity,
    /// Optional parameter name to update on the requester.
    pub param_name: Option<String>,
    /// The selected file path.
    pub file_path: PathBuf,
}

impl Message for FileSelected {}

/// Root backdrop marker of an open File Selector modal.
#[derive(Component, Debug)]
pub struct FileSelectorModal {
    pub requester: Entity,
    #[cfg(not(target_arch = "wasm32"))]
    current_path: PathBuf,
    #[cfg(not(target_arch = "wasm32"))]
    extensions: Vec<String>,
    #[cfg(not(target_arch = "wasm32"))]
    param_name: Option<String>,
}

/// Inner dialog window marker for backdrop-click filtering and `UiScale` scaling.
#[derive(Component, Debug)]
struct FileSelectorWindow;

/// Baseline (`UiScale == 1.0`) `Node` layout for zoom-invariant File Selector widgets.
#[derive(Component, Debug, Clone)]
struct FileSelectorBaseNode(Node);

/// Baseline (`UiScale == 1.0`) font size in logical pixels for File Selector text.
#[derive(Component, Debug, Clone, Copy)]
struct FileSelectorBaseFont(f32);

/// Marker for current directory text updated when navigating directories.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Component, Debug)]
struct FileSelectorPathText;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Component, Debug)]
struct FileListContent;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Component, Debug)]
struct FileListScrollContainer;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Component, Debug)]
struct FileEntry {
    path: PathBuf,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Component, Debug)]
struct DirEntry {
    path: PathBuf,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Component, Debug)]
struct ParentDirEntry;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Component, Debug)]
struct CloseSelectorButton;

#[derive(Debug, Default)]
struct FileSelectorScaleCache {
    last_scale: f32,
    last_viewport: Vec2,
}

const MIN_MODAL_UI_SCALE: f32 = 0.20;
const MAX_MODAL_UI_SCALE: f32 = 5.0;
const VIEWPORT_WIDTH_LIMIT: f32 = 0.92;
const VIEWPORT_HEIGHT_LIMIT: f32 = 0.88;
const DEFAULT_VIEWPORT: Vec2 = Vec2::new(1600.0, 900.0);
const DIALOG_WIDTH: f32 = 680.0;
const DIALOG_HEIGHT: f32 = 560.0;
const SCALE_EPS: f32 = 1e-4;
#[cfg(not(target_arch = "wasm32"))]
const DIALOG_MAX_WIDTH_PCT: f32 = 92.0;
#[cfg(not(target_arch = "wasm32"))]
const DIALOG_MAX_HEIGHT_PCT: f32 = 90.0;
#[cfg(not(target_arch = "wasm32"))]
const CLOSE_BTN_RADIUS: f32 = 6.0;
#[cfg(not(target_arch = "wasm32"))]
const LIST_CORNER_RADIUS: f32 = 6.0;
#[cfg(not(target_arch = "wasm32"))]
const ENTRY_CORNER_RADIUS: f32 = 4.0;
#[cfg(not(target_arch = "wasm32"))]
const THUMB_RIGHT_PX: f32 = 2.0;
#[cfg(not(target_arch = "wasm32"))]
const THUMB_TOP_PX: f32 = 4.0;
#[cfg(not(target_arch = "wasm32"))]
const THUMB_WIDTH_PX: f32 = 3.5;
#[cfg(not(target_arch = "wasm32"))]
const THUMB_HEIGHT_PX: f32 = 40.0;
#[cfg(not(target_arch = "wasm32"))]
const THUMB_RADIUS_PX: f32 = 2.0;

fn inverse_selector_scale(ui_scale: Option<&UiScale>) -> f32 {
    let raw = ui_scale.map_or(1.0, |s| s.0);
    let clamped = if raw.is_finite() {
        raw.clamp(MIN_MODAL_UI_SCALE, MAX_MODAL_UI_SCALE)
    } else {
        1.0
    };
    1.0 / clamped
}

fn write_scaled_node(target: &mut Node, base: &Node, s: f32, keep_top: bool) {
    let prev_top = target.top;
    *target = scaled_node_px(base, s);
    if keep_top {
        target.top = prev_top;
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn fs_node(node: Node, inv_scale: f32) -> (Node, FileSelectorBaseNode) {
    let scaled = scaled_node_px(&node, inv_scale);
    (scaled, FileSelectorBaseNode(node))
}

#[cfg(not(target_arch = "wasm32"))]
fn fs_font(font: &Handle<Font>, size_px: f32, inv_scale: f32) -> (TextFont, FileSelectorBaseFont) {
    (
        TextFont {
            font: bevy::text::FontSource::Handle(font.clone()),
            font_size: bevy::text::FontSize::Px(size_px * inv_scale),
            ..default()
        },
        FileSelectorBaseFont(size_px),
    )
}

/// Plugin registering the zoom-invariant File Selector modal and systems.
#[derive(Debug)]
pub struct FileSelectorPlugin;

impl Plugin for FileSelectorPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<LoadFileRequest>()
            .add_message::<FileSelected>()
            .add_systems(
                Update,
                (
                    handle_load_file_request,
                    handle_file_selector_interactions,
                    handle_generic_file_selection,
                ),
            )
            .add_systems(
                PostUpdate,
                sync_file_selector_hud_scale.before(bevy::ui::UiSystems::Layout),
            );

        #[cfg(target_arch = "wasm32")]
        {
            let (tx, rx) = crossbeam_channel::unbounded();
            app.insert_resource(crate::ui::file_dialog_web::WebFileReceiver(rx));
            app.insert_resource(crate::ui::file_dialog_web::WebFileSender(tx));
            app.init_resource::<crate::ui::file_dialog_web::WebFileStore>();
            app.add_systems(Update, poll_web_file_dialog);
        }
    }
}

type SelectorAddedFilter = Or<(
    Added<FileSelectorBaseNode>,
    Added<FileSelectorBaseFont>,
    Added<FileSelectorWindow>,
)>;

type SelectorChildNodeQuery<'w, 's> =
    Query<'w, 's, (&'static mut Node, &'static FileSelectorBaseNode), Without<FileSelectorWindow>>;

fn sync_file_selector_hud_scale(
    ui_scale: Option<Res<UiScale>>,
    window_q: Query<&Window, With<PrimaryWindow>>,
    added_q: Query<(), SelectorAddedFilter>,
    mut win_q: Query<(&mut Node, &FileSelectorBaseNode), With<FileSelectorWindow>>,
    mut child_q: SelectorChildNodeQuery,
    mut font_q: Query<(&mut TextFont, &FileSelectorBaseFont)>,
    mut cache: Local<FileSelectorScaleCache>,
) {
    if win_q.is_empty() {
        return;
    }
    let inv = inverse_selector_scale(ui_scale.as_deref());
    let clamped = 1.0 / inv;
    let viewport = window_q.iter().next().map_or(DEFAULT_VIEWPORT, |w| {
        Vec2::new(w.width().max(1.0), w.height().max(1.0))
    });
    let changed = (clamped - cache.last_scale).abs() > SCALE_EPS
        || (viewport - cache.last_viewport).length_squared() > SCALE_EPS;
    if !changed && added_q.is_empty() {
        return;
    }
    cache.last_scale = clamped;
    cache.last_viewport = viewport;

    let screen_w = DIALOG_WIDTH.min(viewport.x * VIEWPORT_WIDTH_LIMIT);
    let screen_h = DIALOG_HEIGHT.min(viewport.y * VIEWPORT_HEIGHT_LIMIT);

    for (mut node, base) in &mut win_q {
        write_scaled_node(&mut node, &base.0, inv, false);
        node.width = Val::Px(screen_w * inv);
        node.height = Val::Px(screen_h * inv);
    }
    for (mut node, base) in &mut child_q {
        let keep_top = base.0.position_type == PositionType::Absolute && node.top != Val::Px(0.0);
        write_scaled_node(&mut node, &base.0, inv, keep_top);
    }
    for (mut font, base) in &mut font_q {
        let target = bevy::text::FontSize::Px(base.0 * inv);
        if font.font_size != target {
            font.font_size = target;
        }
    }
}

/// Canonical parameter key storing browser-uploaded samples directly into the virtual `Files` library.
#[cfg(target_arch = "wasm32")]
pub const WEB_LIBRARY_AUDIO_PARAM: &str = "web_library_audio";

#[cfg(target_arch = "wasm32")]
fn poll_web_file_dialog(
    receiver: Res<crate::ui::file_dialog_web::WebFileReceiver>,
    pending_req: Option<Res<crate::ui::file_dialog_web::PendingFileRequest>>,
    mut file_selected_writer: MessageWriter<FileSelected>,
    mut file_store: ResMut<crate::ui::file_dialog_web::WebFileStore>,
    mut commands: Commands,
) {
    if pending_req
        .as_ref()
        .is_some_and(|req| req.requester == Entity::PLACEHOLDER && req.param_name.is_none())
    {
        return;
    }
    while let Ok(outcome) = receiver.0.try_recv() {
        match outcome {
            crate::ui::file_dialog_web::WebFileDialogOutcome::Cancelled => {
                commands.remove_resource::<crate::ui::file_dialog_web::PendingFileRequest>();
            }
            crate::ui::file_dialog_web::WebFileDialogOutcome::Selected { name, data } => {
                if let Some(req) = &pending_req {
                    let uuid = uuid::Uuid::new_v4().to_string();
                    let is_audio = req.param_name.as_deref().is_some_and(|p| {
                        matches!(p, "sample_path" | "ir_path" | WEB_LIBRARY_AUDIO_PARAM)
                    });
                    file_store.insert_named(uuid.clone(), name.clone(), data, is_audio);

                    if req.param_name.as_deref() != Some(WEB_LIBRARY_AUDIO_PARAM) {
                        file_selected_writer.write(FileSelected {
                            requester: req.requester,
                            param_name: req.param_name.clone(),
                            file_path: PathBuf::from(format!("mem://{uuid}")),
                        });
                    }
                    info!("Web file loaded and stored as mem://{uuid} (original name: {name})");
                    commands.remove_resource::<crate::ui::file_dialog_web::PendingFileRequest>();
                } else {
                    warn!("Received web file but no pending request found!");
                }
            }
        }
    }
}

fn handle_generic_file_selection(
    mut events: MessageReader<FileSelected>,
    mut app_events: MessageWriter<crate::core::events::AppEvent>,
    mut load_events: MessageWriter<crate::audio::persistence::LoadGraphEvent>,
    nodes: Query<&crate::audio::graph::NodeId>,
) {
    use crate::core::events::AppEvent;

    for event in events.read() {
        if let Some(param_name) = &event.param_name {
            if let Ok(node_id) = nodes.get(event.requester) {
                app_events.write(AppEvent::ParameterStringChange {
                    node_id: node_id.0,
                    param_name: param_name.clone(),
                    value: event.file_path.to_string_lossy().to_string(),
                });
                info!(
                    "File selected for node {:?} param {}: {:?}",
                    node_id, param_name, event.file_path
                );
            } else {
                warn!(
                    "File selected for entity {:?} which has no NodeId",
                    event.requester
                );
            }
        } else if event.requester == Entity::PLACEHOLDER {
            let path_str = event.file_path.to_string_lossy().to_string();
            info!("Project file selected via dialog: {path_str}");
            load_events.write(crate::audio::persistence::LoadGraphEvent(Some(path_str)));
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod native_layout {
    use bevy::prelude::Color;

    use crate::ui::theme::Theme;

    pub const MODAL_OVERLAY_BG: Color = Color::srgba(0.10, 0.12, 0.15, 0.42);
    pub const DIALOG_BG: Color = Theme::CHASSIS_ALUMINUM;
    pub const DIALOG_BORDER_COLOR: Color = Theme::CHASSIS_BORDER;
    pub const DIALOG_BORDER_PX: f32 = 1.5;
    pub const LIST_INSET_BG: Color = Color::srgb(0.895, 0.898, 0.882);
    pub const LIST_INSET_BORDER_COLOR: Color = Theme::CHASSIS_SEAM;
    pub const SCROLL_THUMB_COLOR: Color = Color::srgba(0.30, 0.33, 0.38, 0.38);
    /// Global Z-index for `FileSelectorModal` (above `LibraryBrowser` 300 & `DocumentationModal` 310).
    pub const MODAL_Z_INDEX: i32 = 320;
    pub const DIALOG_PADDING: f32 = 18.0;
    pub const DIALOG_BORDER_RADIUS: f32 = 8.0;
    pub const HEADER_HEIGHT: f32 = 36.0;
    pub const HEADER_MARGIN_BOTTOM: f32 = 8.0;
    pub const HEADER_FONT_SIZE: f32 = 19.0;
    pub const CLOSE_BUTTON_SIZE: f32 = 30.0;
    pub const PATH_FONT_SIZE: f32 = 12.0;
    pub const PATH_MARGIN_BOTTOM: f32 = 10.0;
    pub const LIST_CONTENT_PADDING: f32 = 6.0;
}

#[cfg(not(target_arch = "wasm32"))]
fn canonicalize_or_join_cwd(path: &Path) -> PathBuf {
    match std::fs::canonicalize(path) {
        Ok(canonical) => canonical,
        Err(err) => {
            debug!("Could not canonicalize FileSelector path {path:?}: {err}");
            if path.is_relative() {
                match std::env::current_dir() {
                    Ok(cwd) => cwd.join(path),
                    Err(cwd_err) => {
                        warn!("Failed to resolve current_dir fallback: {cwd_err}");
                        path.to_path_buf()
                    }
                }
            } else {
                path.to_path_buf()
            }
        }
    }
}

/// Resolves and canonicalizes the initial directory so relative `.` paths never yield `""` on parent navigation.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
fn resolve_initial_directory(initial: Option<&Path>) -> PathBuf {
    if let Some(path) = initial
        && !path.as_os_str().is_empty()
    {
        return canonicalize_or_join_cwd(path);
    }
    match std::env::current_dir() {
        Ok(cwd) => canonicalize_or_join_cwd(&cwd),
        Err(err) => {
            warn!("Failed to resolve current_dir for FileSelector: {err}");
            canonicalize_or_join_cwd(Path::new("."))
        }
    }
}

/// Computes the non-empty parent directory of `current`, canonicalizing relative paths first.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
fn parent_directory(current: &Path) -> Option<PathBuf> {
    let base = if current.is_relative() {
        canonicalize_or_join_cwd(current)
    } else {
        current.to_path_buf()
    };
    base.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_modal_header(commands: &mut Commands, font_main: &Handle<Font>, inv_scale: f32) -> Entity {
    use native_layout::{CLOSE_BUTTON_SIZE, HEADER_FONT_SIZE, HEADER_HEIGHT, HEADER_MARGIN_BOTTOM};
    commands
        .spawn((fs_node(
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(HEADER_HEIGHT),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                margin: UiRect::bottom(Val::Px(HEADER_MARGIN_BOTTOM)),
                ..default()
            },
            inv_scale,
        ),))
        .with_children(|h| {
            h.spawn((
                Text::new("Select File"),
                fs_font(font_main, HEADER_FONT_SIZE, inv_scale),
                TextColor(Theme::INK_PRIMARY),
            ));

            h.spawn((
                Button,
                fs_node(
                    Node {
                        width: Val::Px(CLOSE_BUTTON_SIZE),
                        height: Val::Px(CLOSE_BUTTON_SIZE),
                        border_radius: BorderRadius::all(Val::Px(CLOSE_BTN_RADIUS)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    inv_scale,
                ),
                BackgroundColor(Color::NONE),
                CloseSelectorButton,
            ))
            .with_children(|b| {
                let close_icon = crate::ui::widgets::svg_icons::spawn_svg_icon(
                    b,
                    crate::ui::widgets::svg_icons::SvgIconKind::CloseX,
                    12.5 * inv_scale,
                    Theme::INK_SECONDARY,
                );
                b.commands()
                    .entity(close_icon)
                    .insert(FileSelectorBaseNode(Node {
                        width: Val::Px(12.5),
                        height: Val::Px(12.5),
                        flex_shrink: 0.0,
                        ..default()
                    }));
            });
        })
        .id()
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_path_display(
    commands: &mut Commands,
    path: &Path,
    font_mono: &Handle<Font>,
    inv_scale: f32,
) -> Entity {
    use native_layout::{PATH_FONT_SIZE, PATH_MARGIN_BOTTOM};
    commands
        .spawn((
            Text::new(path.to_string_lossy()),
            TextLayout::no_wrap(),
            fs_font(font_mono, PATH_FONT_SIZE, inv_scale),
            TextColor(Theme::INK_MUTED),
            fs_node(
                Node {
                    margin: UiRect::bottom(Val::Px(PATH_MARGIN_BOTTOM)),
                    ..default()
                },
                inv_scale,
            ),
            FileSelectorPathText,
        ))
        .id()
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_scroll_file_list(commands: &mut Commands, inv_scale: f32) -> (Entity, Entity) {
    use native_layout::{
        LIST_CONTENT_PADDING, LIST_INSET_BG, LIST_INSET_BORDER_COLOR, SCROLL_THUMB_COLOR,
    };
    let list_container = commands
        .spawn((
            fs_node(
                Node {
                    width: Val::Percent(100.0),
                    flex_basis: Val::Px(0.0),
                    flex_grow: 1.0,
                    flex_shrink: 1.0,
                    min_height: Val::Px(0.0),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(LIST_CORNER_RADIUS)),
                    overflow: Overflow::clip_y(),
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                inv_scale,
            ),
            BackgroundColor(LIST_INSET_BG),
            BorderColor::from(LIST_INSET_BORDER_COLOR),
            Interaction::default(),
            ScrollContainer::default(),
            bevy::ui::RelativeCursorPosition::default(),
            FileListScrollContainer,
        ))
        .id();

    let content = commands
        .spawn((
            fs_node(
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(LIST_CONTENT_PADDING)),
                    ..default()
                },
                inv_scale,
            ),
            FileListContent,
        ))
        .id();

    let thumb = commands
        .spawn((
            fs_node(
                Node {
                    position_type: PositionType::Absolute,
                    right: Val::Px(THUMB_RIGHT_PX),
                    top: Val::Px(THUMB_TOP_PX),
                    width: Val::Px(THUMB_WIDTH_PX),
                    height: Val::Px(THUMB_HEIGHT_PX),
                    border_radius: BorderRadius::all(Val::Px(THUMB_RADIUS_PX)),
                    ..default()
                },
                inv_scale,
            ),
            BackgroundColor(SCROLL_THUMB_COLOR),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            ScrollThumb,
        ))
        .id();

    commands.entity(list_container).add_child(content);
    commands.entity(list_container).add_child(thumb);
    (list_container, content)
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_file_selector_modal(
    commands: &mut Commands,
    req: &LoadFileRequest,
    (font_main, font_mono): (&Handle<Font>, &Handle<Font>),
    initial_path: &Path,
    children_query: &Query<&Children>,
    overlay_cam: Option<Entity>,
    inv_scale: f32,
) {
    use native_layout::{
        DIALOG_BG, DIALOG_BORDER_COLOR, DIALOG_BORDER_PX, DIALOG_BORDER_RADIUS, DIALOG_PADDING,
        MODAL_OVERLAY_BG, MODAL_Z_INDEX,
    };

    let mut modal_cmd = commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(MODAL_OVERLAY_BG),
        GlobalZIndex(MODAL_Z_INDEX),
        FileSelectorModal {
            requester: req.requester,
            current_path: initial_path.to_path_buf(),
            extensions: req.extensions.clone(),
            param_name: req.param_name.clone(),
        },
        bevy::ui::FocusPolicy::Block,
        Interaction::default(),
    ));
    if let Some(cam) = overlay_cam {
        modal_cmd.insert((
            UiTargetCamera(cam),
            bevy::camera::visibility::RenderLayers::layer(1),
        ));
    }
    let modal = modal_cmd.id();

    let window = commands
        .spawn((
            fs_node(
                Node {
                    width: Val::Px(DIALOG_WIDTH),
                    height: Val::Px(DIALOG_HEIGHT),
                    max_width: Val::Percent(DIALOG_MAX_WIDTH_PCT),
                    max_height: Val::Percent(DIALOG_MAX_HEIGHT_PCT),
                    flex_direction: FlexDirection::Column,
                    border: UiRect::all(Val::Px(DIALOG_BORDER_PX)),
                    padding: UiRect::all(Val::Px(DIALOG_PADDING)),
                    border_radius: BorderRadius::all(Val::Px(DIALOG_BORDER_RADIUS)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                inv_scale,
            ),
            BackgroundColor(DIALOG_BG),
            BorderColor::from(DIALOG_BORDER_COLOR),
            FileSelectorWindow,
            bevy::ui::FocusPolicy::Block,
            Interaction::default(),
        ))
        .id();

    commands.entity(modal).add_child(window);

    let header = spawn_modal_header(commands, font_main, inv_scale);
    commands.entity(window).add_child(header);

    let path_text = spawn_path_display(commands, initial_path, font_mono, inv_scale);
    commands.entity(window).add_child(path_text);

    let (list_container, content) = spawn_scroll_file_list(commands, inv_scale);
    commands.entity(window).add_child(list_container);

    refresh_file_list(
        commands,
        content,
        initial_path,
        &req.extensions,
        (font_main, inv_scale),
        children_query,
    );
}

#[cfg(target_arch = "wasm32")]
fn handle_load_file_request(
    mut commands: Commands,
    mut events: MessageReader<LoadFileRequest>,
    web_sender: Res<crate::ui::file_dialog_web::WebFileSender>,
) {
    for req in events.read() {
        let accept = req
            .extensions
            .iter()
            .map(|e| format!(".{e}"))
            .collect::<Vec<_>>()
            .join(",");
        crate::ui::file_dialog_web::spawn_file_dialog(&accept, web_sender.0.clone());
        commands.insert_resource(crate::ui::file_dialog_web::PendingFileRequest {
            requester: req.requester,
            param_name: req.param_name.clone(),
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn handle_load_file_request(
    mut commands: Commands,
    mut events: MessageReader<LoadFileRequest>,
    asset_server: Res<AssetServer>,
    overlay_cam_q: Query<Entity, With<crate::ui::editor::OverlayCamera>>,
    existing_modals: Query<(), With<FileSelectorModal>>,
    children_query: Query<&Children>,
    ui_scale: Option<Res<UiScale>>,
) {
    if !existing_modals.is_empty() {
        events.clear();
        return;
    }
    let Some(req) = events.read().last() else {
        return;
    };

    let font_main: Handle<Font> = asset_server.load(Theme::font_main());
    let font_mono: Handle<Font> = asset_server.load(Theme::font_mono());
    let initial_path = resolve_initial_directory(req.initial_directory.as_deref());
    let overlay_cam = overlay_cam_q.iter().next();
    let inv_scale = inverse_selector_scale(ui_scale.as_deref());

    spawn_file_selector_modal(
        &mut commands,
        req,
        (&font_main, &font_mono),
        &initial_path,
        &children_query,
        overlay_cam,
        inv_scale,
    );
}

#[cfg(not(target_arch = "wasm32"))]
const FILE_ENTRY_HEIGHT: f32 = 28.0;
#[cfg(not(target_arch = "wasm32"))]
const FILE_ENTRY_FONT_SIZE: f32 = 14.0;
#[cfg(not(target_arch = "wasm32"))]
const FILE_ENTRY_PADDING: f32 = 10.0;
#[cfg(not(target_arch = "wasm32"))]
const FILE_ENTRY_MARGIN: f32 = 2.0;

#[cfg(not(target_arch = "wasm32"))]
fn refresh_file_list(
    commands: &mut Commands,
    parent: Entity,
    path: &Path,
    extensions: &[String],
    (font, inv_scale): (&Handle<Font>, f32),
    children_query: &Query<&Children>,
) {
    if let Ok(children) = children_query.get(parent) {
        for &child in children {
            commands.entity(child).try_despawn();
        }
    }

    let (dirs, files) = scan_directory(path, extensions);

    commands.entity(parent).with_children(|p| {
        if parent_directory(path).is_some() {
            spawn_entry_button(
                p,
                "..",
                (font, inv_scale),
                Theme::INK_SECONDARY,
                ParentDirEntry,
            );
        }

        for dir in dirs {
            let name = dir
                .file_name()
                .map_or_else(String::new, |os| os.to_string_lossy().into_owned());
            spawn_entry_button(
                p,
                &format!("{name}/"),
                (font, inv_scale),
                Theme::INK_PRIMARY,
                DirEntry { path: dir },
            );
        }

        for file in files {
            let name = file
                .file_name()
                .map_or_else(String::new, |os| os.to_string_lossy().into_owned());
            spawn_entry_button(
                p,
                &name,
                (font, inv_scale),
                Theme::INK_SECONDARY,
                FileEntry { path: file },
            );
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn scan_directory(path: &Path, extensions: &[String]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut dirs = Vec::new();
    let mut files = Vec::new();

    let entries = match std::fs::read_dir(path) {
        Ok(entries) => entries,
        Err(e) => {
            warn!("Failed to read directory {path:?}: {e}");
            return (dirs, files);
        }
    };
    for entry_res in entries {
        let entry = match entry_res {
            Ok(e) => e,
            Err(e) => {
                debug!("Skipping unreadable directory entry in {path:?}: {e}");
                continue;
            }
        };
        let entry_path = entry.path();
        if entry_path.is_dir() {
            dirs.push(entry_path);
        } else if entry_path.is_file() {
            if extensions.is_empty() {
                files.push(entry_path);
            } else if let Some(ext) = entry_path.extension() {
                let ext_str = ext.to_string_lossy();
                if extensions.iter().any(|e| e.eq_ignore_ascii_case(&ext_str)) {
                    files.push(entry_path);
                }
            }
        }
    }

    dirs.sort();
    files.sort();
    (dirs, files)
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_entry_button<C: Component>(
    parent: &mut ChildSpawnerCommands,
    label: &str,
    (font, inv_scale): (&Handle<Font>, f32),
    text_color: Color,
    marker: C,
) {
    parent
        .spawn((
            Button,
            fs_node(
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(FILE_ENTRY_HEIGHT),
                    align_items: AlignItems::Center,
                    padding: UiRect::horizontal(Val::Px(FILE_ENTRY_PADDING)),
                    margin: UiRect::bottom(Val::Px(FILE_ENTRY_MARGIN)),
                    border_radius: BorderRadius::all(Val::Px(ENTRY_CORNER_RADIUS)),
                    ..default()
                },
                inv_scale,
            ),
            BackgroundColor(Color::NONE),
            marker,
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new(label),
                TextLayout::no_wrap(),
                fs_font(font, FILE_ENTRY_FONT_SIZE, inv_scale),
                TextColor(text_color),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));
        });
}

#[cfg(not(target_arch = "wasm32"))]
type RowHoverQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (
        Changed<Interaction>,
        Or<(
            With<FileEntry>,
            With<DirEntry>,
            With<ParentDirEntry>,
            With<CloseSelectorButton>,
        )>,
    ),
>;

#[cfg(not(target_arch = "wasm32"))]
#[derive(bevy::ecs::system::SystemParam)]
struct FileSelectorInteractionsParams<'w, 's> {
    commands: Commands<'w, 's>,
    asset_server: Res<'w, AssetServer>,
    ui_scale: Option<Res<'w, UiScale>>,
    theme_mode: Option<Res<'w, crate::ui::theme::WorkspaceThemeMode>>,
    keyboard: Option<Res<'w, ButtonInput<KeyCode>>>,
    key_events: Option<MessageReader<'w, 's, bevy::input::keyboard::KeyboardInput>>,
    escape_latch: Option<ResMut<'w, crate::ui::keybindings::EscapeKeyLatch>>,
    modal_query: Query<
        'w,
        's,
        (
            Entity,
            Ref<'static, Interaction>,
            &'static mut FileSelectorModal,
        ),
    >,
    window_query: Query<'w, 's, &'static Interaction, With<FileSelectorWindow>>,
    close_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<CloseSelectorButton>)>,
    parent_query: Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<ParentDirEntry>)>,
    dir_query: Query<'w, 's, (&'static Interaction, &'static DirEntry), Changed<Interaction>>,
    file_query: Query<'w, 's, (&'static Interaction, &'static FileEntry), Changed<Interaction>>,
    hover_query: RowHoverQuery<'w, 's>,
    scroll_query: Query<'w, 's, &'static mut ScrollContainer, With<FileListScrollContainer>>,
    path_text_query: Query<'w, 's, &'static mut Text, With<FileSelectorPathText>>,
    content_query: Query<'w, 's, (Entity, &'static mut Node), With<FileListContent>>,
    file_selected_writer: MessageWriter<'w, FileSelected>,
    children_query: Query<'w, 's, &'static Children>,
}

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Debug for FileSelectorInteractionsParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileSelectorInteractionsParams")
            .finish_non_exhaustive()
    }
}

#[cfg(target_arch = "wasm32")]
fn handle_file_selector_interactions() {}

#[cfg(not(target_arch = "wasm32"))]
fn handle_file_selector_interactions(mut params: FileSelectorInteractionsParams) {
    let Ok((modal_entity, modal_inter, mut modal_state)) = params.modal_query.single_mut() else {
        return;
    };

    let row_hover_bg = crate::ui::theme::WorkspaceThemeMode::resolve(params.theme_mode.as_deref())
        .palette()
        .chassis_keycap_hover;
    for (inter, mut bg) in &mut params.hover_query {
        let target = match *inter {
            Interaction::Hovered | Interaction::Pressed => row_hover_bg,
            Interaction::None => Color::NONE,
        };
        if bg.0 != target {
            bg.0 = target;
        }
    }

    let esc_pressed = params
        .keyboard
        .as_ref()
        .is_some_and(|kb| kb.just_pressed(KeyCode::Escape))
        || params.key_events.as_mut().is_some_and(|ke| {
            ke.read().any(|ev| {
                ev.state == bevy::input::ButtonState::Pressed
                    && (ev.key_code == KeyCode::Escape
                        || matches!(ev.logical_key, bevy::input::keyboard::Key::Escape))
            })
        });
    let close_clicked = params
        .close_query
        .iter()
        .any(|i| *i == Interaction::Pressed);
    let dialog_active = params
        .window_query
        .iter()
        .any(|i| matches!(*i, Interaction::Pressed | Interaction::Hovered));
    let backdrop_clicked = modal_inter.is_changed()
        && *modal_inter == Interaction::Pressed
        && !dialog_active
        && !close_clicked;

    if esc_pressed || close_clicked || backdrop_clicked {
        if esc_pressed && let Some(ref mut latch) = params.escape_latch {
            latch.consume();
        }
        params.commands.entity(modal_entity).try_despawn();
        return;
    }

    let Ok((content_entity, mut content_node)) = params.content_query.single_mut() else {
        return;
    };

    for (interaction, entry) in &params.file_query {
        if *interaction == Interaction::Pressed {
            params.file_selected_writer.write(FileSelected {
                requester: modal_state.requester,
                param_name: modal_state.param_name.clone(),
                file_path: entry.path.clone(),
            });
            params.commands.entity(modal_entity).try_despawn();
            return;
        }
    }

    let mut navigated_to = None;
    if params
        .parent_query
        .iter()
        .any(|i| *i == Interaction::Pressed)
    {
        navigated_to = parent_directory(&modal_state.current_path);
    }
    if navigated_to.is_none() {
        navigated_to = params
            .dir_query
            .iter()
            .find(|(i, _)| **i == Interaction::Pressed)
            .map(|(_, entry)| entry.path.clone());
    }

    if let Some(next_path) = navigated_to {
        modal_state.current_path = next_path;
        for mut scroll in &mut params.scroll_query {
            scroll.scroll_offset = 0.0;
            scroll.is_dragging = false;
        }
        content_node.top = Val::Px(0.0);
        let path_str = modal_state.current_path.to_string_lossy().into_owned();
        for mut txt in &mut params.path_text_query {
            txt.0.clone_from(&path_str);
        }
        let font = params.asset_server.load(Theme::font_main());
        let inv_scale = inverse_selector_scale(params.ui_scale.as_deref());
        refresh_file_list(
            &mut params.commands,
            content_entity,
            &modal_state.current_path,
            &modal_state.extensions,
            (&font, inv_scale),
            &params.children_query,
        );
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_initial_directory_and_parent_never_yield_empty_path() {
        let resolved_none = resolve_initial_directory(None);
        assert!(
            resolved_none.is_absolute(),
            "Default path must be canonical/absolute"
        );

        let resolved_dot = resolve_initial_directory(Some(Path::new(".")));
        assert!(
            resolved_dot.is_absolute(),
            "Dot path must canonicalize to absolute path"
        );

        if let Some(parent) = parent_directory(Path::new(".")) {
            assert!(
                !parent.as_os_str().is_empty(),
                "parent_directory('.') must never return Path::new(\"\")"
            );
        }
    }

    #[test]
    fn test_file_selector_duplicate_guard_z320_scale_escape_and_scroll_reset() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Font>()
            .init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(UiScale(2.0))
            .add_message::<crate::core::events::AppEvent>()
            .add_message::<crate::audio::persistence::LoadGraphEvent>()
            .add_plugins(FileSelectorPlugin);

        let overlay_cam = app.world_mut().spawn(crate::ui::editor::OverlayCamera).id();
        let req = LoadFileRequest {
            requester: Entity::PLACEHOLDER,
            param_name: None,
            extensions: vec![],
            initial_directory: None,
        };
        app.world_mut().write_message(req.clone());
        app.world_mut().write_message(req);
        app.update();

        // Duplicate requests in the same frame spawn only 1 modal.
        let modal_count = app
            .world_mut()
            .query_filtered::<Entity, With<FileSelectorModal>>()
            .iter(app.world())
            .count();
        assert_eq!(modal_count, 1);

        let (z, cam) = app
            .world_mut()
            .query_filtered::<(&GlobalZIndex, &UiTargetCamera), With<FileSelectorModal>>()
            .single(app.world())
            .expect("FileSelectorModal must exist");
        assert_eq!(z.0, 320);
        assert_eq!(cam.0, overlay_cam);

        let win_node = app
            .world_mut()
            .query_filtered::<&Node, With<FileSelectorWindow>>()
            .single(app.world())
            .expect("FileSelectorWindow must exist");
        assert_eq!(win_node.width, Val::Px(DIALOG_WIDTH * 0.5));
        assert_eq!(win_node.height, Val::Px(DIALOG_HEIGHT * 0.5));

        // Scroll down then navigate up via .. -> scroll offset must reset to 0.
        for mut scroll in app
            .world_mut()
            .query_filtered::<&mut ScrollContainer, With<FileListScrollContainer>>()
            .iter_mut(app.world_mut())
        {
            scroll.scroll_offset = -150.0;
        }
        if let Some(parent_btn) = app
            .world_mut()
            .query_filtered::<Entity, With<ParentDirEntry>>()
            .iter(app.world())
            .next()
        {
            *app.world_mut()
                .get_mut::<Interaction>(parent_btn)
                .expect("ParentDirEntry should have Interaction") = Interaction::Pressed;
            app.update();

            let scroll = app
                .world_mut()
                .query_filtered::<&ScrollContainer, With<FileListScrollContainer>>()
                .single(app.world())
                .expect("ScrollContainer should exist");
            assert_eq!(
                scroll.scroll_offset, 0.0,
                "Directory change must reset ScrollContainer.scroll_offset to 0.0"
            );
            let modal = app
                .world_mut()
                .query::<&FileSelectorModal>()
                .single(app.world())
                .expect("FileSelectorModal should still be open");
            assert!(
                !modal.current_path.as_os_str().is_empty(),
                "Navigating to parent directory must never produce an empty path"
            );
        }

        // Pressing Escape must close FileSelectorModal.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        app.update();
        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<FileSelectorModal>>()
                .iter(app.world())
                .count(),
            0,
            "Pressing Escape must close FileSelectorModal"
        );
    }
}
