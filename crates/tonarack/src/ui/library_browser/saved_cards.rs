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
        DeleteUserPresetEvent, LoadGraphEvent, SaveUserPresetEvent, USER_PRESET_URI_PREFIX,
        UserPresetLibrary, UserSavedPresetMeta,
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
const DELETE_BTN_SIZE: f32 = 24.0;
const DELETE_BTN_RADIUS: f32 = 4.0;
const DELETE_ICON_SIZE: f32 = 10.5;
const EMPTY_SAVED_HINT: &str = "No saved presets yet — tap Save Current to store this patch.";
const EMPTY_HINT_FONT_SIZE: f32 = 12.5;

/// Shared marker on both factory and user-saved preset cards for responsive column scaling.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct LibraryGridCard;

/// Header action button saving the live graph directly into `UserPresetLibrary`.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SaveCurrentPresetButton;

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

/// Borderless delete button inside a [`LibrarySavedPresetItem`] card.
#[derive(Component, Debug, Clone)]
pub struct DeleteSavedPresetButton(pub String);

/// Subtle empty-state message shown when `Saved` tab has zero user presets.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct EmptySavedPresetsHint;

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
        Without<LibrarySavedPresetItem>,
        Without<DeleteSavedPresetButton>,
    ),
>;

type DeleteBtnQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        &'static DeleteSavedPresetButton,
        &'static mut BackgroundColor,
    ),
    (
        With<DeleteSavedPresetButton>,
        Without<LibrarySavedPresetItem>,
        Without<SaveCurrentPresetButton>,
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
        Without<DeleteSavedPresetButton>,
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

type SavedCardResources<'w, 's> = (
    Option<Res<'w, UserPresetLibrary>>,
    Option<Res<'w, AssetServer>>,
    Option<Res<'w, UiScale>>,
    Option<Res<'w, WorkspaceThemeMode>>,
    Option<Res<'w, Touches>>,
    Local<'s, Option<String>>,
);

type SavedCardWriters<'w> = (
    MessageWriter<'w, SaveUserPresetEvent>,
    MessageWriter<'w, DeleteUserPresetEvent>,
    MessageWriter<'w, LoadGraphEvent>,
);

type SavedCardActionButtons<'w, 's> = (SaveBtnQuery<'w, 's>, DeleteBtnQuery<'w, 's>);

/// Handles `+ Save Current`, saved-card load & delete clicks, and live grid refresh on save/delete.
pub fn handle_library_saved_presets(
    mut commands: Commands,
    mut modal_q: SavedModalQuery,
    (mut save_btn_q, mut del_btn_q): SavedCardActionButtons,
    mut saved_card_q: SavedCardQuery,
    mut support: SavedCardSupportQueries,
    (user_lib, asset_server, ui_scale, theme_mode, touches, mut pending_touch_id): SavedCardResources,
    (mut save_writer, mut del_writer, mut load_writer): SavedCardWriters,
) {
    let Ok((modal_entity, mut active_filter, mut search_query)) = modal_q.single_mut() else {
        *pending_touch_id = None;
        return;
    };

    let mode = WorkspaceThemeMode::resolve(theme_mode.as_deref());
    let palette = mode.palette();
    let close_hover_bg = if mode.is_dark() {
        palette.chassis_keycap_hover
    } else {
        CLOSE_BTN_BG_HOVER
    };

    // 1. `+ Save Current` action: uses search text as preset name when non-empty, switches to Saved.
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

    // 2. Delete button on saved cards (absorbs click so parent card does not load).
    let mut deleted_id: Option<String> = None;
    let mut any_delete_active = false;
    for (inter, del_btn, mut bg) in &mut del_btn_q {
        match *inter {
            Interaction::Pressed => {
                any_delete_active = true;
                *bg = BackgroundColor(close_hover_bg);
                if deleted_id.is_none() {
                    deleted_id = Some(del_btn.0.clone());
                }
            }
            Interaction::Hovered => {
                any_delete_active = true;
                *bg = BackgroundColor(close_hover_bg);
            }
            Interaction::None => {
                *bg = BackgroundColor(CLOSE_BTN_BG_REST);
            }
        }
    }
    if let Some(id) = deleted_id {
        del_writer.write(DeleteUserPresetEvent(id));
        *pending_touch_id = None;
        return;
    }

    // 3. Reconcile saved card entities whenever `UserPresetLibrary` changed while modal is open.
    if let Some(lib) = user_lib.as_ref()
        && lib.is_changed()
    {
        reconcile_saved_cards(
            &mut commands,
            lib,
            active_filter.0,
            &search_query.0,
            (asset_server.as_deref(), ui_scale.as_deref()),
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
    let touch_down = touches
        .as_deref()
        .is_some_and(|t| t.iter().next().is_some());
    let touch_released = touches.as_deref().is_some_and(Touches::any_just_released);
    let scrolled_far = support.4.iter().any(|(sc, _)| sc.exceeded_tap_slop());
    if scrolled_far || any_delete_active {
        *pending_touch_id = None;
    }
    if touch_released
        && !scrolled_far
        && !any_delete_active
        && let Some(chosen_id) = pending_touch_id.take()
    {
        load_writer.write(LoadGraphEvent(Some(format!(
            "{USER_PRESET_URI_PREFIX}{chosen_id}"
        ))));
        commands_despawn_recursive(modal_entity, &mut commands, &support.5);
        return;
    }
    if !touch_down {
        *pending_touch_id = None;
    }

    for (_, inter, item, mut bg, node) in &mut saved_card_q {
        if node.display == Display::None {
            continue;
        }
        match *inter {
            Interaction::Pressed if !any_delete_active => {
                bg.0 = card_pressed_bg;
                if touch_down {
                    if !scrolled_far {
                        *pending_touch_id = Some(item.id.clone());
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
