//! `File` and `Edit` dropdown menu builders for `TopPanel`.

use bevy::prelude::*;
use vut::{Button, Interaction};

#[cfg(not(target_os = "android"))]
use super::FileMenuItemImport;
use super::{
    ClearButtonText, EditMenu, EditMenuButton, EditMenuItemFit, EditMenuItemKind,
    EditMenuItemLabel, EditMenuItemRedo, EditMenuItemShortcut, EditMenuItemUndo,
    EditMenuSelectionAction, FileMenu, FileMenuButton, FileMenuItemClear,
    FileMenuItemCollectAndSave, FileMenuItemExport, FileMenuItemLoad, FileMenuItemSave,
    MENU_ITEM_FONT_SIZE_PX, TOP_PANEL_BORDER_PX, TOP_PANEL_HAIRLINE, TOP_PANEL_RADIUS_PX,
    TopPanelMenuEntry, TopPanelTooltipKind,
    hud_scale::{top_panel_font, top_panel_node},
    spawn_top_bar_button,
};
use crate::ui::{theme::Theme, widgets::svg_icons::SvgIconKind};

const DROPDOWN_MENU_Z_INDEX: i32 = 300;
/// Baseline logical width of `FileMenu` / `EditMenu` dropdowns accommodating shortcut labels.
pub const DROPDOWN_MENU_WIDTH_PX: f32 = 228.0;
const DROPDOWN_MENU_PAD_PX: f32 = 6.0;
const MENU_SHORTCUT_FONT_SIZE_PX: f32 = 11.0;
const DROPDOWN_MENU_BG: Color = Theme::CHASSIS_ALUMINUM;

fn spawn_menu_divider(menu: &mut ChildSpawnerCommands) {
    menu.spawn((
        top_panel_node(Node {
            width: Val::Percent(100.0),
            height: Val::Px(1.0),
            margin: UiRect::vertical(Val::Px(4.0)),
            ..default()
        }),
        BackgroundColor(Theme::CHASSIS_SEAM),
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
    ));
}

fn spawn_menu_item_with_shortcut(
    menu: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    mono_font: &Handle<Font>,
    label: &str,
    shortcut: Option<&str>,
    edit_kind: Option<EditMenuItemKind>,
    marker: impl Component,
) -> Entity {
    let mut btn_cmd = menu.spawn((
        Button,
        top_panel_node(Node {
            width: Val::Percent(100.0),
            padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
            margin: UiRect::bottom(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(4.0)),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: Val::Px(10.0),
            ..default()
        }),
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
        BackgroundColor(Color::NONE),
        TopPanelMenuEntry,
        marker,
    ));
    if let Some(kind) = edit_kind {
        btn_cmd.insert(kind);
    }
    let mut label_entity = Entity::PLACEHOLDER;
    btn_cmd.with_children(|btn| {
        let mut lbl_cmd = btn.spawn((
            Text::new(label),
            TextLayout::no_wrap(),
            top_panel_font(font, MENU_ITEM_FONT_SIZE_PX),
            TextColor(Theme::INK_PRIMARY),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ));
        if edit_kind.is_some() {
            lbl_cmd.insert((EditMenuItemLabel, crate::ui::theme::FixedThemeSurface));
        }
        label_entity = lbl_cmd.id();
        if let Some(hint) = shortcut {
            let mut hint_cmd = btn.spawn((
                Text::new(hint),
                TextLayout::no_wrap(),
                top_panel_font(mono_font, MENU_SHORTCUT_FONT_SIZE_PX),
                TextColor(Theme::INK_MUTED),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));
            if edit_kind.is_some() {
                hint_cmd.insert((EditMenuItemShortcut, crate::ui::theme::FixedThemeSurface));
            }
        }
    });
    label_entity
}

fn spawn_clear_menu_item(
    menu: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    mono_font: &Handle<Font>,
) {
    let label_entity = spawn_menu_item_with_shortcut(
        menu,
        font,
        mono_font,
        "New Patch",
        None,
        None,
        FileMenuItemClear,
    );
    menu.commands()
        .entity(label_entity)
        .insert((crate::ui::theme::FixedThemeSurface, ClearButtonText));
}

pub(super) fn build_file_menu_section(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    mono_font: &Handle<Font>,
) {
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|menu_root| {
            spawn_top_bar_button(
                menu_root,
                font,
                SvgIconKind::DocumentFile,
                "File",
                TopPanelTooltipKind::FileMenu,
                FileMenuButton,
            );
            menu_root
                .spawn((
                    top_panel_node(Node {
                        position_type: PositionType::Absolute,
                        top: Val::Percent(100.0),
                        right: Val::Px(0.0),
                        flex_direction: FlexDirection::Column,
                        width: Val::Px(DROPDOWN_MENU_WIDTH_PX),
                        display: Display::None,
                        padding: UiRect::all(Val::Px(DROPDOWN_MENU_PAD_PX)),
                        border: UiRect::all(Val::Px(TOP_PANEL_BORDER_PX)),
                        border_radius: BorderRadius::all(Val::Px(TOP_PANEL_RADIUS_PX)),
                        ..default()
                    }),
                    BackgroundColor(DROPDOWN_MENU_BG),
                    BorderColor::from(TOP_PANEL_HAIRLINE),
                    GlobalZIndex(DROPDOWN_MENU_Z_INDEX),
                    bevy::ui::FocusPolicy::Block,
                    Interaction::default(),
                    FileMenu,
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .with_children(|menu| {
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Save Preset",
                        Some("Ctrl+S"),
                        None,
                        FileMenuItemSave,
                    );
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Presets...",
                        Some("Ctrl+O"),
                        None,
                        FileMenuItemLoad,
                    );
                    #[cfg(not(target_os = "android"))]
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Import...",
                        None,
                        None,
                        FileMenuItemImport,
                    );
                    #[cfg(target_arch = "wasm32")]
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Download Patch",
                        None,
                        None,
                        FileMenuItemCollectAndSave,
                    );
                    #[cfg(target_os = "android")]
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Export Patch",
                        None,
                        None,
                        FileMenuItemCollectAndSave,
                    );
                    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Collect All & Save",
                        None,
                        None,
                        FileMenuItemCollectAndSave,
                    );
                    spawn_menu_divider(menu);
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Export Audio...",
                        None,
                        None,
                        FileMenuItemExport,
                    );
                    spawn_menu_divider(menu);
                    spawn_clear_menu_item(menu, font, mono_font);
                });
        });
}

pub(super) fn build_edit_menu_section(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    mono_font: &Handle<Font>,
) {
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|menu_root| {
            spawn_top_bar_button(
                menu_root,
                font,
                SvgIconKind::UndoEdit,
                "Edit",
                TopPanelTooltipKind::EditMenu,
                EditMenuButton,
            );
            menu_root
                .spawn((
                    top_panel_node(Node {
                        position_type: PositionType::Absolute,
                        top: Val::Percent(100.0),
                        right: Val::Px(0.0),
                        flex_direction: FlexDirection::Column,
                        width: Val::Px(DROPDOWN_MENU_WIDTH_PX),
                        display: Display::None,
                        padding: UiRect::all(Val::Px(DROPDOWN_MENU_PAD_PX)),
                        border: UiRect::all(Val::Px(TOP_PANEL_BORDER_PX)),
                        border_radius: BorderRadius::all(Val::Px(TOP_PANEL_RADIUS_PX)),
                        ..default()
                    }),
                    BackgroundColor(DROPDOWN_MENU_BG),
                    BorderColor::from(TOP_PANEL_HAIRLINE),
                    GlobalZIndex(DROPDOWN_MENU_Z_INDEX),
                    bevy::ui::FocusPolicy::Block,
                    Interaction::default(),
                    EditMenu,
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .with_children(|menu| {
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Undo",
                        Some("Ctrl+Z"),
                        Some(EditMenuItemKind::Undo),
                        EditMenuItemUndo,
                    );
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Redo",
                        Some("Ctrl+Y"),
                        Some(EditMenuItemKind::Redo),
                        EditMenuItemRedo,
                    );
                    spawn_menu_divider(menu);
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Select All",
                        Some("Ctrl+A"),
                        Some(EditMenuItemKind::SelectAll),
                        EditMenuSelectionAction::SelectAll,
                    );
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Group",
                        Some("Ctrl+G"),
                        Some(EditMenuItemKind::Group),
                        EditMenuSelectionAction::Group,
                    );
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Ungroup",
                        Some("Ctrl+Shift+G"),
                        Some(EditMenuItemKind::Ungroup),
                        EditMenuSelectionAction::Ungroup,
                    );
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Replace...",
                        Some("Shift+R"),
                        Some(EditMenuItemKind::Replace),
                        EditMenuSelectionAction::Replace,
                    );
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Delete",
                        Some("Del"),
                        Some(EditMenuItemKind::Delete),
                        EditMenuSelectionAction::Delete,
                    );
                    spawn_menu_divider(menu);
                    spawn_menu_item_with_shortcut(
                        menu,
                        font,
                        mono_font,
                        "Fit Patch",
                        Some("Home"),
                        Some(EditMenuItemKind::Fit),
                        EditMenuItemFit,
                    );
                });
        });
}
