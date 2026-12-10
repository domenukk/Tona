//! User-saved preset cards, `+ Save Current`, and delete actions inside `LibraryBrowserModal`.

use bevy::prelude::*;
use vut::{Button, Interaction};

use super::{
    ActiveCategoryFilter, CARD_BG_HOVER, CARD_BG_PRESSED, CARD_BG_REST, CARD_BORDER_RADIUS,
    CARD_HEIGHT, CARD_NAME_FONT_SIZE, CARD_PADDING_X, CARD_PADDING_Y, CARD_ROW_GAP,
    CARD_SUBTITLE_COLOR, CARD_SUBTITLE_FONT_SIZE, CARD_WIDTH, CLOSE_BTN_BG_HOVER,
    CLOSE_BTN_BG_REST, CLOSE_BUTTON_RADIUS, LibraryBrowserModal, LibraryCardTitle,
    LibraryPresetCountBadge, LibraryPresetItem, LibraryPresetsGridContainer,
    LibraryPresetsScrollArea, LibrarySearchQuery, PresetCategoryFilter,
    hud_scale::{
        LibraryBaseNode, LibraryScrollBaseHeight, MAX_MODAL_UI_SCALE, MIN_MODAL_UI_SCALE, lib_font,
        lib_node,
    },
    presets_grid_content_height,
};
use crate::{
    audio::persistence::{
        DeleteUserPresetEvent, LoadGraphEvent, PersistenceStatusToast, SaveUserPresetEvent,
        USER_PRESET_URI_PREFIX, UserPresetLibrary, UserSavedPresetMeta,
        derived_patch_download_filename, read_user_preset_json, set_status_toast,
    },
    ui::{
        library::commands_despawn_recursive,
        theme::{Theme, WorkspaceThemeMode},
        widgets::{
            scroll_container::ScrollContainer,
            svg_icons::{SvgIconKind, spawn_svg_icon},
        },
    },
};

const SAVE_BTN_PAD_X: f32 = 10.0;
const SAVE_BTN_HEIGHT: f32 = 30.0;
const SAVE_BTN_FONT_SIZE: f32 = 12.0;
const IMPORT_BTN_GAP_PX: f32 = 5.0;
const IMPORT_ICON_SIZE_PX: f32 = 12.0;
const DELETE_BTN_SIZE: f32 = 24.0;
const DELETE_BTN_RADIUS: f32 = 4.0;
const DELETE_ICON_SIZE: f32 = 10.5;
const CARD_ACTION_GAP_PX: f32 = 2.0;
const EMPTY_SAVED_HINT: &str = "No saved presets yet — tap Save Current to store this patch.";
const EMPTY_HINT_FONT_SIZE: f32 = 12.5;

/// Shared marker on both factory and user-saved preset cards for responsive column scaling.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct LibraryGridCard;

/// Header action button saving the live graph directly into `UserPresetLibrary`.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SaveCurrentPresetButton;

/// Header action button importing a `.json` patch file from disk or browser picker.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct ImportPresetButton;

/// Card representing one user-saved preset inside `LibraryBrowserModal`.
#[derive(Component, Debug, Clone)]
pub struct LibrarySavedPresetItem {
    /// Persistent UUID identifier.
    pub id: String,
    /// Human-readable display title.
    pub name: String,
    /// Subtitle string (`Saved · N modules · BPM`).
    pub subtitle: String,
}

/// Borderless download (`.json`) button inside a [`LibrarySavedPresetItem`] card.
#[derive(Component, Debug, Clone)]
pub struct DownloadSavedPresetButton {
    /// Persistent UUID identifier.
    pub id: String,
    /// Human-readable display title used to derive the `.json` filename.
    pub name: String,
}

/// Borderless delete button inside a [`LibrarySavedPresetItem`] card.
#[derive(Component, Debug, Clone)]
pub struct DeleteSavedPresetButton(pub String);

/// Subtle empty-state message shown when `Saved` tab has zero user presets.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct EmptySavedPresetsHint;

/// Spawns the borderless monochrome `Import` (`.json`) button beside `+ Save` in the header.
pub(super) fn spawn_import_preset_button(
    actions: &mut ChildSpawnerCommands,
    font_main: &Handle<Font>,
    inv_scale: f32,
) {
    actions
        .spawn((
            Button,
            lib_node(
                Node {
                    height: Val::Px(SAVE_BTN_HEIGHT),
                    padding: UiRect::horizontal(Val::Px(SAVE_BTN_PAD_X)),
                    column_gap: Val::Px(IMPORT_BTN_GAP_PX),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border_radius: BorderRadius::all(Val::Px(CLOSE_BUTTON_RADIUS)),
                    ..default()
                },
                inv_scale,
            ),
            BackgroundColor(CLOSE_BTN_BG_REST),
            BorderColor::from(Color::NONE),
            ImportPresetButton,
            Interaction::default(),
        ))
        .with_children(|btn| {
            let icon = spawn_svg_icon(
                btn,
                SvgIconKind::UploadArrow,
                IMPORT_ICON_SIZE_PX * inv_scale,
                Theme::INK_SECONDARY,
            );
            btn.commands().entity(icon).insert(LibraryBaseNode(Node {
                width: Val::Px(IMPORT_ICON_SIZE_PX),
                height: Val::Px(IMPORT_ICON_SIZE_PX),
                flex_shrink: 0.0,
                ..default()
            }));
            btn.spawn((
                Text::new("Import"),
                lib_font(font_main, SAVE_BTN_FONT_SIZE, inv_scale),
                TextLayout::new(Justify::Center, LineBreak::NoWrap).with_no_wrap(),
                TextColor(Theme::INK_SECONDARY),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));
        });
}

/// Spawns the borderless tonal `+ Save Current` action button in the Preset Library header.
pub(super) fn spawn_save_current_button(
    actions: &mut ChildSpawnerCommands,
    font_main: &Handle<Font>,
    inv_scale: f32,
) {
    actions
        .spawn((
            Button,
            lib_node(
                Node {
                    height: Val::Px(SAVE_BTN_HEIGHT),
                    padding: UiRect::horizontal(Val::Px(SAVE_BTN_PAD_X)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border_radius: BorderRadius::all(Val::Px(CLOSE_BUTTON_RADIUS)),
                    ..default()
                },
                inv_scale,
            ),
            BackgroundColor(Theme::CHASSIS_KEYCAP),
            BorderColor::from(Color::NONE),
            SaveCurrentPresetButton,
            Interaction::default(),
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new("+ Save"),
                lib_font(font_main, SAVE_BTN_FONT_SIZE, inv_scale),
                TextLayout::new(Justify::Center, LineBreak::NoWrap).with_no_wrap(),
                TextColor(Theme::INK_PRIMARY),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));
        });
}

/// Spawns one user-saved preset card matching factory card layout with a borderless delete button.
pub(super) fn spawn_saved_preset_card(
    grid: &mut ChildSpawnerCommands,
    meta: &UserSavedPresetMeta,
    font_main: &Handle<Font>,
    inv_scale: f32,
    visible: bool,
) {
    let subtitle = meta.subtitle();
    grid.spawn((
        Button,
        lib_node(
            Node {
                display: if visible {
                    Display::Flex
                } else {
                    Display::None
                },
                width: Val::Px(CARD_WIDTH),
                height: Val::Px(CARD_HEIGHT),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::FlexStart,
                padding: UiRect::axes(Val::Px(CARD_PADDING_X), Val::Px(CARD_PADDING_Y)),
                border_radius: BorderRadius::all(Val::Px(CARD_BORDER_RADIUS)),
                row_gap: Val::Px(CARD_ROW_GAP),
                ..default()
            },
            inv_scale,
        ),
        BackgroundColor(CARD_BG_REST),
        BorderColor::from(Color::NONE),
        LibraryGridCard,
        LibrarySavedPresetItem {
            id: meta.id.clone(),
            name: meta.name.clone(),
            subtitle: subtitle.clone(),
        },
        Interaction::default(),
    ))
    .with_children(|card| {
        card.spawn((
            lib_node(
                Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    ..default()
                },
                inv_scale,
            ),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ))
        .with_children(|top_row| {
            top_row.spawn((
                Text::new(meta.name.clone()),
                lib_font(font_main, CARD_NAME_FONT_SIZE, inv_scale),
                TextLayout::justify(Justify::Left),
                TextColor(Theme::INK_PRIMARY),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                LibraryCardTitle,
            ));

            top_row
                .spawn((
                    lib_node(
                        Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(CARD_ACTION_GAP_PX),
                            flex_shrink: 0.0,
                            ..default()
                        },
                        inv_scale,
                    ),
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                ))
                .with_children(|actions| {
                    actions
                        .spawn((
                            Button,
                            lib_node(
                                Node {
                                    width: Val::Px(DELETE_BTN_SIZE),
                                    height: Val::Px(DELETE_BTN_SIZE),
                                    flex_shrink: 0.0,
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    border_radius: BorderRadius::all(Val::Px(DELETE_BTN_RADIUS)),
                                    ..default()
                                },
                                inv_scale,
                            ),
                            BackgroundColor(CLOSE_BTN_BG_REST),
                            BorderColor::from(Color::NONE),
                            DownloadSavedPresetButton {
                                id: meta.id.clone(),
                                name: meta.name.clone(),
                            },
                            Interaction::default(),
                        ))
                        .with_children(|dl_btn| {
                            let icon = spawn_svg_icon(
                                dl_btn,
                                SvgIconKind::DownloadArrow,
                                DELETE_ICON_SIZE * inv_scale,
                                Theme::INK_MUTED,
                            );
                            dl_btn.commands().entity(icon).insert(LibraryBaseNode(Node {
                                width: Val::Px(DELETE_ICON_SIZE),
                                height: Val::Px(DELETE_ICON_SIZE),
                                flex_shrink: 0.0,
                                ..default()
                            }));
                        });

                    actions
                        .spawn((
                            Button,
                            lib_node(
                                Node {
                                    width: Val::Px(DELETE_BTN_SIZE),
                                    height: Val::Px(DELETE_BTN_SIZE),
                                    flex_shrink: 0.0,
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    border_radius: BorderRadius::all(Val::Px(DELETE_BTN_RADIUS)),
                                    ..default()
                                },
                                inv_scale,
                            ),
                            BackgroundColor(CLOSE_BTN_BG_REST),
                            BorderColor::from(Color::NONE),
                            DeleteSavedPresetButton(meta.id.clone()),
                            Interaction::default(),
                        ))
                        .with_children(|del_btn| {
                            let icon = spawn_svg_icon(
                                del_btn,
                                SvgIconKind::CloseX,
                                DELETE_ICON_SIZE * inv_scale,
                                Theme::INK_MUTED,
                            );
                            del_btn
                                .commands()
                                .entity(icon)
                                .insert(LibraryBaseNode(Node {
                                    width: Val::Px(DELETE_ICON_SIZE),
                                    height: Val::Px(DELETE_ICON_SIZE),
                                    flex_shrink: 0.0,
                                    ..default()
                                }));
                        });
                });
        });

        card.spawn((
            Text::new(subtitle),
            lib_font(font_main, CARD_SUBTITLE_FONT_SIZE, inv_scale),
            TextLayout::justify(Justify::Left),
            TextColor(CARD_SUBTITLE_COLOR),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ));
    });
}

/// Spawns the empty-state guidance row displayed when `Saved` has zero matching user presets.
pub(super) fn spawn_empty_saved_hint(
    grid: &mut ChildSpawnerCommands,
    font_main: &Handle<Font>,
    inv_scale: f32,
    visible: bool,
) {
    grid.spawn((
        lib_node(
            Node {
                display: if visible {
                    Display::Flex
                } else {
                    Display::None
                },
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(6.0), Val::Px(18.0)),
                ..default()
            },
            inv_scale,
        ),
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
        EmptySavedPresetsHint,
    ))
    .with_children(|row| {
        row.spawn((
            Text::new(EMPTY_SAVED_HINT),
            lib_font(font_main, EMPTY_HINT_FONT_SIZE, inv_scale),
            TextColor(Theme::INK_MUTED),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ));
    });
}

/// Returns whether a saved preset matches the active category chip and lowercase search string.
#[must_use]
pub(super) fn saved_preset_matches(
    item: &LibrarySavedPresetItem,
    filter: PresetCategoryFilter,
    search_lower: &str,
) -> bool {
    let cat_ok = matches!(
        filter,
        PresetCategoryFilter::All | PresetCategoryFilter::Saved
    );
    if !cat_ok {
        return false;
    }
    search_lower.is_empty()
        || item.name.to_ascii_lowercase().contains(search_lower)
        || item.subtitle.to_ascii_lowercase().contains(search_lower)
}

type SavedModalQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut ActiveCategoryFilter,
        &'static mut LibrarySearchQuery,
    ),
    With<LibraryBrowserModal>,
>;

type SaveBtnQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (
        Changed<Interaction>,
        With<SaveCurrentPresetButton>,
        Without<ImportPresetButton>,
        Without<LibrarySavedPresetItem>,
        Without<DeleteSavedPresetButton>,
        Without<DownloadSavedPresetButton>,
    ),
>;

type ImportBtnQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (
        Changed<Interaction>,
        With<ImportPresetButton>,
        Without<SaveCurrentPresetButton>,
        Without<LibrarySavedPresetItem>,
        Without<DeleteSavedPresetButton>,
        Without<DownloadSavedPresetButton>,
    ),
>;

type DownloadBtnQuery<'w, 's> = Query<
    'w,
    's,
    (
        Ref<'static, Interaction>,
        &'static DownloadSavedPresetButton,
        &'static mut BackgroundColor,
    ),
    (
        With<DownloadSavedPresetButton>,
        Without<DeleteSavedPresetButton>,
        Without<LibrarySavedPresetItem>,
        Without<SaveCurrentPresetButton>,
        Without<ImportPresetButton>,
    ),
>;

type DeleteBtnQuery<'w, 's> = Query<
    'w,
    's,
    (
        Ref<'static, Interaction>,
        &'static DeleteSavedPresetButton,
        &'static mut BackgroundColor,
    ),
    (
        With<DeleteSavedPresetButton>,
        Without<DownloadSavedPresetButton>,
        Without<LibrarySavedPresetItem>,
        Without<SaveCurrentPresetButton>,
        Without<ImportPresetButton>,
    ),
>;

type SavedCardQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Interaction,
        &'static LibrarySavedPresetItem,
        &'static mut BackgroundColor,
        &'static mut Node,
    ),
    (
        Without<SaveCurrentPresetButton>,
        Without<ImportPresetButton>,
        Without<DeleteSavedPresetButton>,
        Without<DownloadSavedPresetButton>,
        Without<LibraryPresetItem>,
        Without<EmptySavedPresetsHint>,
    ),
>;

type SavedCardSupportQueries<'w, 's> = (
    Query<'w, 's, Entity, With<LibraryPresetsGridContainer>>,
    Query<'w, 's, (&'static LibraryPresetItem, &'static mut Node), Without<EmptySavedPresetsHint>>,
    Query<'w, 's, &'static mut Node, With<EmptySavedPresetsHint>>,
    Query<'w, 's, &'static mut Text, With<LibraryPresetCountBadge>>,
    Query<
        'w,
        's,
        (
            &'static mut ScrollContainer,
            &'static mut LibraryScrollBaseHeight,
        ),
        With<LibraryPresetsScrollArea>,
    >,
    Query<'w, 's, &'static Children>,
);

/// Timeout (seconds) before an armed 2-click saved-preset delete button disarms automatically.
const DELETE_CONFIRM_TIMEOUT_SECS: f64 = 2.5;
/// Destructive confirmation background fill when a saved preset's delete button is armed.
const DELETE_ARMED_BG: Color = Color::srgba(0.88, 0.16, 0.16, 0.34);

/// Tracks two-click confirmation state for deleting a saved user preset.
#[derive(Debug, Default)]
pub struct SavedDeleteConfirmState {
    pub armed_id: Option<String>,
    pub armed_since_secs: f64,
}

#[derive(bevy::ecs::system::SystemParam, Debug)]
pub struct SavedCardResources<'w, 's> {
    pub user_lib: Option<Res<'w, UserPresetLibrary>>,
    pub asset_server: Option<Res<'w, AssetServer>>,
    pub ui_scale: Option<Res<'w, UiScale>>,
    pub theme_mode: Option<Res<'w, WorkspaceThemeMode>>,
    pub touches: Option<Res<'w, Touches>>,
    pub toast: Option<ResMut<'w, PersistenceStatusToast>>,
    pub time: Option<Res<'w, Time>>,
    pub pending_touch_id: Local<'s, Option<String>>,
    pub delete_confirm: Local<'s, SavedDeleteConfirmState>,
    #[cfg(target_arch = "wasm32")]
    pub web_sender: Option<Res<'w, crate::ui::file_dialog_web::WebFileSender>>,
    #[cfg(target_arch = "wasm32")]
    pub web_file_store: Option<Res<'w, crate::ui::file_dialog_web::WebFileStore>>,
    #[cfg(target_arch = "wasm32")]
    pub registry: Option<Res<'w, crate::core::module::ModuleRegistry>>,
}

type SavedCardWriters<'w> = (
    MessageWriter<'w, SaveUserPresetEvent>,
    MessageWriter<'w, DeleteUserPresetEvent>,
    MessageWriter<'w, LoadGraphEvent>,
);

type SavedCardActionButtons<'w, 's> = (
    SaveBtnQuery<'w, 's>,
    ImportBtnQuery<'w, 's>,
    DownloadBtnQuery<'w, 's>,
    DeleteBtnQuery<'w, 's>,
);

fn download_saved_preset_json(
    id: &str,
    name: &str,
    toast: Option<&mut PersistenceStatusToast>,
    time: Option<&Time>,
    #[cfg(target_arch = "wasm32")] web_file_store: Option<
        &crate::ui::file_dialog_web::WebFileStore,
    >,
    #[cfg(target_arch = "wasm32")] registry: Option<&crate::core::module::ModuleRegistry>,
) {
    let json = match read_user_preset_json(id) {
        Ok(raw) => raw,
        Err(err) => {
            error!("Failed reading saved preset '{id}' for download: {err}");
            set_status_toast(toast, time, format!("Download failed: {err}"));
            return;
        }
    };
    let filename = derived_patch_download_filename(name);
    #[cfg(target_arch = "wasm32")]
    {
        if let (Some(store), Some(reg)) = (web_file_store, registry) {
            match crate::audio::persistence::pack_saved_json_with_mem_assets(
                &json,
                reg,
                name,
                |uuid| {
                    store
                        .files
                        .get(uuid)
                        .map(|bytes| (bytes.as_slice(), store.names.get(uuid).map(String::as_str)))
                },
            ) {
                Ok(Some(packed)) => {
                    let zip_name = crate::audio::persistence::derived_patch_bundle_filename(name);
                    crate::ui::file_dialog_web::trigger_web_binary_download(
                        &zip_name,
                        crate::audio::persistence::PATCH_BUNDLE_MIME,
                        &packed.zip_bytes,
                    );
                    set_status_toast(
                        toast,
                        time,
                        crate::audio::persistence::build_bundle_download_toast_message(
                            &zip_name,
                            packed.bundled_count,
                            packed.missing_count,
                        ),
                    );
                    return;
                }
                Ok(None) => {}
                Err(err) => {
                    warn!("Saved preset .zip bundle fallback to .json for '{name}': {err}");
                }
            }
        }
        crate::audio::persistence::trigger_browser_download(&filename, &json);
        let has_mem = json.contains("mem://");
        set_status_toast(
            toast,
            time,
            crate::audio::persistence::build_download_toast_message(&filename, has_mem),
        );
    }
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Tona Patch", &["json"])
            .set_file_name(&filename)
            .save_file()
        {
            match crate::audio::persistence::write_json_to_file_checked(&path, &json) {
                Ok(()) => set_status_toast(toast, time, format!("Exported: {filename}")),
                Err(err) => {
                    error!("{err}");
                    set_status_toast(toast, time, format!("Export failed: {err}"));
                }
            }
        }
    }
    #[cfg(target_os = "android")]
    {
        if let Some(parent) = crate::audio::persistence::resolve_native_user_presets_dir()
            .and_then(|b| b.parent().map(std::path::Path::to_path_buf))
        {
            let dir = parent.join("exports");
            if let Err(err) = std::fs::create_dir_all(&dir) {
                error!(
                    "Failed creating Android export dir {}: {err}",
                    dir.display()
                );
                set_status_toast(toast, time, format!("Export failed: {err}"));
                return;
            }
            let target = dir.join(&filename);
            match crate::audio::persistence::write_json_to_file_checked(&target, &json) {
                Ok(()) => set_status_toast(toast, time, format!("Exported: {filename}")),
                Err(err) => {
                    error!("{err}");
                    set_status_toast(toast, time, format!("Export failed: {err}"));
                }
            }
        }
    }
}

/// Handles `+ Save`, `Import`, saved-card load/download/delete clicks, and live grid refresh.
pub fn handle_library_saved_presets(
    mut commands: Commands,
    mut modal_q: SavedModalQuery,
    (mut save_btn_q, mut import_btn_q, mut dl_btn_q, mut del_btn_q): SavedCardActionButtons,
    mut saved_card_q: SavedCardQuery,
    mut support: SavedCardSupportQueries,
    mut resources: SavedCardResources,
    (mut save_writer, mut del_writer, mut load_writer): SavedCardWriters,
) {
    let Ok((modal_entity, mut active_filter, mut search_query)) = modal_q.single_mut() else {
        *resources.pending_touch_id = None;
        return;
    };

    let mode = WorkspaceThemeMode::resolve(resources.theme_mode.as_deref());
    let palette = mode.palette();
    let close_hover_bg = if mode.is_dark() {
        palette.chassis_keycap_hover
    } else {
        CLOSE_BTN_BG_HOVER
    };

    // 1. `+ Save` action: uses search text as preset name when non-empty, switches to Saved.
    for (inter, mut bg) in &mut save_btn_q {
        match *inter {
            Interaction::Pressed => {
                *bg = BackgroundColor(palette.top_bar_btn_pressed);
                let custom_name =
                    (!search_query.0.trim().is_empty()).then(|| search_query.0.clone());
                save_writer.write(SaveUserPresetEvent(custom_name));
                if !search_query.0.is_empty() {
                    search_query.0.clear();
                }
                if active_filter.0 != PresetCategoryFilter::Saved {
                    active_filter.0 = PresetCategoryFilter::Saved;
                }
            }
            Interaction::Hovered => *bg = BackgroundColor(palette.chassis_keycap_hover),
            Interaction::None => *bg = BackgroundColor(palette.chassis_keycap),
        }
    }

    // 1b. `Import` (`.json`) header button.
    let mut import_clicked = false;
    for (inter, mut bg) in &mut import_btn_q {
        match *inter {
            Interaction::Pressed => {
                *bg = BackgroundColor(palette.top_bar_btn_pressed);
                import_clicked = true;
            }
            Interaction::Hovered => *bg = BackgroundColor(palette.chassis_keycap_hover),
            Interaction::None => *bg = BackgroundColor(CLOSE_BTN_BG_REST),
        }
    }
    if import_clicked {
        #[cfg(target_arch = "wasm32")]
        {
            crate::audio::persistence::spawn_web_patch_upload_dialog(
                &mut commands,
                resources.web_sender.as_deref(),
            );
            commands_despawn_recursive(modal_entity, &mut commands, &support.5);
            return;
        }
        #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
        {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Tona Patch", &["json", "zip"])
                .set_title("Import Patch")
                .pick_file()
            {
                load_writer.write(LoadGraphEvent(Some(path.to_string_lossy().to_string())));
                commands_despawn_recursive(modal_entity, &mut commands, &support.5);
                return;
            }
        }
        #[cfg(target_os = "android")]
        {
            active_filter.0 = PresetCategoryFilter::Saved;
        }
    }

    // 2. Download & Delete buttons on saved cards (edge-triggered, 2-click delete confirmation,
    //    and absorb hover/click so parent card does not load).
    let now_secs = resources
        .time
        .as_deref()
        .map_or(0.0, Time::elapsed_secs_f64);
    if resources.delete_confirm.armed_id.is_some()
        && resources.time.is_some()
        && now_secs - resources.delete_confirm.armed_since_secs >= DELETE_CONFIRM_TIMEOUT_SECS
    {
        resources.delete_confirm.armed_id = None;
    }

    let mut download_req: Option<(String, String)> = None;
    let mut deleted_id: Option<String> = None;
    let mut any_card_action_active = false;
    for (inter, dl_btn, mut bg) in &mut dl_btn_q {
        match *inter {
            Interaction::Pressed => {
                any_card_action_active = true;
                *bg = BackgroundColor(close_hover_bg);
                if inter.is_changed() && download_req.is_none() {
                    download_req = Some((dl_btn.id.clone(), dl_btn.name.clone()));
                }
            }
            Interaction::Hovered => {
                any_card_action_active = true;
                *bg = BackgroundColor(close_hover_bg);
            }
            Interaction::None => {
                *bg = BackgroundColor(CLOSE_BTN_BG_REST);
            }
        }
    }
    for (inter, del_btn, mut bg) in &mut del_btn_q {
        let is_armed = resources.delete_confirm.armed_id.as_deref() == Some(del_btn.0.as_str());
        match *inter {
            Interaction::Pressed => {
                any_card_action_active = true;
                if inter.is_changed() && deleted_id.is_none() {
                    if is_armed {
                        resources.delete_confirm.armed_id = None;
                        deleted_id = Some(del_btn.0.clone());
                    } else {
                        resources.delete_confirm.armed_id = Some(del_btn.0.clone());
                        resources.delete_confirm.armed_since_secs = now_secs;
                        set_status_toast(
                            resources.toast.as_deref_mut(),
                            resources.time.as_deref(),
                            "Click delete again to remove preset".to_string(),
                        );
                    }
                }
                *bg = BackgroundColor(DELETE_ARMED_BG);
            }
            Interaction::Hovered => {
                any_card_action_active = true;
                *bg = BackgroundColor(if is_armed {
                    DELETE_ARMED_BG
                } else {
                    close_hover_bg
                });
            }
            Interaction::None => {
                *bg = BackgroundColor(if is_armed {
                    DELETE_ARMED_BG
                } else {
                    CLOSE_BTN_BG_REST
                });
            }
        }
    }
    if let Some((id, name)) = download_req {
        download_saved_preset_json(
            &id,
            &name,
            resources.toast.as_deref_mut(),
            resources.time.as_deref(),
            #[cfg(target_arch = "wasm32")]
            resources.web_file_store.as_deref(),
            #[cfg(target_arch = "wasm32")]
            resources.registry.as_deref(),
        );
        *resources.pending_touch_id = None;
        return;
    }
    if let Some(id) = deleted_id {
        del_writer.write(DeleteUserPresetEvent(id));
        *resources.pending_touch_id = None;
        return;
    }

    // 3. Reconcile saved card entities whenever `UserPresetLibrary` changed while modal is open.
    if let Some(lib) = resources.user_lib.as_ref()
        && lib.is_changed()
    {
        reconcile_saved_cards(
            &mut commands,
            lib,
            active_filter.0,
            &search_query.0,
            (
                resources.asset_server.as_deref(),
                resources.ui_scale.as_deref(),
            ),
            &mut saved_card_q,
            &mut support,
        );
        return;
    }

    // 4. Saved card hover + click/tap to load (with touch-scroll slop guard).
    let (card_rest_bg, card_hover_bg, card_pressed_bg) = if mode.is_dark() {
        (
            palette.card_surface_bg,
            palette.card_hover_bg,
            palette.chassis_keycap_hover,
        )
    } else {
        (CARD_BG_REST, CARD_BG_HOVER, CARD_BG_PRESSED)
    };
    let touch_down = resources
        .touches
        .as_deref()
        .is_some_and(|t| t.iter().next().is_some());
    let touch_released = resources
        .touches
        .as_deref()
        .is_some_and(Touches::any_just_released);
    let scrolled_far = support.4.iter().any(|(sc, _)| sc.exceeded_tap_slop());
    if scrolled_far || any_card_action_active {
        *resources.pending_touch_id = None;
    }
    if touch_released
        && !scrolled_far
        && !any_card_action_active
        && let Some(chosen_id) = resources.pending_touch_id.take()
    {
        load_writer.write(LoadGraphEvent(Some(format!(
            "{USER_PRESET_URI_PREFIX}{chosen_id}"
        ))));
        commands_despawn_recursive(modal_entity, &mut commands, &support.5);
        return;
    }
    if !touch_down {
        *resources.pending_touch_id = None;
    }

    for (_, inter, item, mut bg, node) in &mut saved_card_q {
        if node.display == Display::None {
            continue;
        }
        match *inter {
            Interaction::Pressed if !any_card_action_active => {
                bg.0 = card_pressed_bg;
                if touch_down {
                    if !scrolled_far {
                        *resources.pending_touch_id = Some(item.id.clone());
                    }
                } else if !scrolled_far {
                    load_writer.write(LoadGraphEvent(Some(format!(
                        "{USER_PRESET_URI_PREFIX}{}",
                        item.id
                    ))));
                    commands_despawn_recursive(modal_entity, &mut commands, &support.5);
                    return;
                }
            }
            Interaction::Hovered | Interaction::Pressed => {
                if bg.0 != card_hover_bg {
                    bg.0 = card_hover_bg;
                }
            }
            Interaction::None => {
                if bg.0 != card_rest_bg {
                    bg.0 = card_rest_bg;
                }
            }
        }
    }
}

fn reconcile_saved_cards(
    commands: &mut Commands,
    lib: &UserPresetLibrary,
    active_filter: PresetCategoryFilter,
    search_raw: &str,
    (asset_server, ui_scale): (Option<&AssetServer>, Option<&UiScale>),
    saved_card_q: &mut SavedCardQuery,
    support: &mut SavedCardSupportQueries,
) {
    for (ent, ..) in saved_card_q.iter() {
        commands_despawn_recursive(ent, commands, &support.5);
    }
    let search_lower = search_raw.trim().to_ascii_lowercase();
    let inv_scale =
        1.0 / ui_scale.map_or(1.0, |s| s.0.clamp(MIN_MODAL_UI_SCALE, MAX_MODAL_UI_SCALE));

    let mut visible_saved = 0usize;
    if let (Some(grid_ent), Some(assets)) = (support.0.iter().next(), asset_server) {
        let font_main = assets.load(Theme::font_main());
        commands.entity(grid_ent).with_children(|grid| {
            for meta in &lib.entries {
                let probe = LibrarySavedPresetItem {
                    id: meta.id.clone(),
                    name: meta.name.clone(),
                    subtitle: meta.subtitle(),
                };
                let vis = saved_preset_matches(&probe, active_filter, &search_lower);
                if vis {
                    visible_saved += 1;
                }
                spawn_saved_preset_card(grid, meta, &font_main, inv_scale, vis);
            }
        });
    }

    let mut visible_factory = 0usize;
    for (item, mut node) in &mut support.1 {
        let show = active_filter.matches(item.0)
            && (search_lower.is_empty()
                || item.0.name().to_ascii_lowercase().contains(&search_lower)
                || item
                    .0
                    .category()
                    .to_ascii_lowercase()
                    .contains(&search_lower));
        if show {
            visible_factory += 1;
        }
        let desired = if show { Display::Flex } else { Display::None };
        if node.display != desired {
            node.display = desired;
        }
    }

    let total = visible_saved + visible_factory;
    let show_empty_hint = active_filter == PresetCategoryFilter::Saved && total == 0;
    for mut hint_node in &mut support.2 {
        hint_node.display = if show_empty_hint {
            Display::Flex
        } else {
            Display::None
        };
    }
    let label = if total == 1 {
        "1 preset".to_string()
    } else {
        format!("{total} presets")
    };
    for mut txt in &mut support.3 {
        if txt.0 != label {
            txt.0.clone_from(&label);
        }
    }
    let base_h = presets_grid_content_height(total);
    for (mut sc, mut sc_base) in &mut support.4 {
        sc_base.0 = base_h;
        sc.content_height = Some(base_h * inv_scale);
        sc.scroll_offset = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_browser_spawns_import_and_per_card_download_and_absorbs_click() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Font>()
            .init_resource::<PersistenceStatusToast>()
            .insert_resource(UserPresetLibrary {
                entries: vec![UserSavedPresetMeta {
                    id: "../malformed-for-toast-test".to_string(),
                    name: "Sunset Lead".to_string(),
                    node_count: 3,
                    wire_count: 2,
                    bpm_tenths: 1240,
                    saved_epoch_secs: 100,
                }],
            })
            .add_message::<SaveUserPresetEvent>()
            .add_message::<DeleteUserPresetEvent>()
            .add_message::<LoadGraphEvent>()
            .add_systems(Update, handle_library_saved_presets);

        let overlay_cam = app.world_mut().spawn(crate::ui::editor::OverlayCamera).id();
        let assets = app.world().resource::<AssetServer>().clone();
        {
            let mut cmds = app.world_mut().commands();
            super::super::spawn_library_browser_modal_with_filter(
                &mut cmds,
                &assets,
                overlay_cam,
                PresetCategoryFilter::Saved,
            );
        }
        app.update();

        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<ImportPresetButton>>()
                .iter(app.world())
                .count(),
            1,
            "LibraryBrowserModal header must spawn ImportPresetButton"
        );
        let dl_ent = app
            .world_mut()
            .query_filtered::<Entity, With<DownloadSavedPresetButton>>()
            .single(app.world())
            .expect("Saved preset card must spawn DownloadSavedPresetButton");
        let card_ent = app
            .world_mut()
            .query_filtered::<Entity, With<LibrarySavedPresetItem>>()
            .single(app.world())
            .expect("Saved preset card must exist");

        // Pressing Download while card also sees Pressed must trigger Download (not load card).
        *app.world_mut()
            .get_mut::<Interaction>(dl_ent)
            .expect("Interaction") = Interaction::Pressed;
        *app.world_mut()
            .get_mut::<Interaction>(card_ent)
            .expect("Interaction") = Interaction::Pressed;
        app.update();

        let modal_still_open = app
            .world_mut()
            .query_filtered::<Entity, With<LibraryBrowserModal>>()
            .iter(app.world())
            .count();
        assert_eq!(
            modal_still_open, 1,
            "Clicking DownloadSavedPresetButton must absorb click and NOT load/close modal"
        );
        let toast = app.world().resource::<PersistenceStatusToast>();
        let (msg, _) = toast
            .active
            .as_ref()
            .expect("Unreadable preset download must surface error in PersistenceStatusToast");
        assert!(
            msg.starts_with("Download failed:"),
            "Unexpected download error toast: {msg}"
        );
    }
}
