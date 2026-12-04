mod export_modal;
mod guide;
mod handlers_and_tests;
mod hud_scale;
#[cfg(test)]
mod tests;
mod tooltip;

use bevy::prelude::*;
pub use export_modal::{
    ExportModalBitDepth, ExportModalCloseButton, ExportModalConfirmButton, ExportModalDuration,
    ExportModalFilenamePreview, ExportModalFormat, ExportModalOption, ExportModalOptionButton,
    ExportModalSampleRate, ExportModalTail, ExportModalTarget, ExportSettingsModal,
    ExportSettingsModalWindow, ExportSettingsState, handle_export_modal_interactions,
    spawn_export_settings_modal,
};
pub use guide::{
    BpmDirectEditState, EditMenuItemFit, FileMenuItemImport, HelpGuideButton,
    TransportBeatRewindButton, handle_top_panel_guide_and_utility_actions,
};
pub use handlers_and_tests::{
    TopPanelParams, TopPanelQueries, handle_top_panel_interactions, sync_top_panel_transport_hud,
    update_top_panel_hover_visuals,
};
pub use hud_scale::{
    OfflineRenderTask, SpawnCassetteOnComplete, TopPanelBaseFont, TopPanelBaseNode,
    sync_top_panel_hud_scale, update_render_progress,
};
use hud_scale::{top_panel_font, top_panel_node};
use tooltip::spawn_top_panel_tooltip;
pub use tooltip::{
    TopPanelTooltip, TopPanelTooltipKind, TopPanelTooltipText, sync_top_panel_tooltip,
};
use vut::{Button, Interaction};

use crate::ui::{
    theme::Theme,
    widgets::svg_icons::{SvgIconKind, spawn_svg_icon},
};

const TOP_PANEL_EDGE_OFFSET_PX: f32 = 10.0;
const TOP_PANEL_COL_GAP_PX: f32 = 6.0;
const TOP_PANEL_PAD_X_PX: f32 = 8.0;
const TOP_PANEL_PAD_Y_PX: f32 = 5.0;
const TOP_PANEL_BORDER_PX: f32 = 1.5;
const TOP_PANEL_RADIUS_PX: f32 = 5.0;
const TOP_PANEL_Z_INDEX: i32 = 200;
const DROPDOWN_MENU_Z_INDEX: i32 = 300;
const DROPDOWN_MENU_WIDTH_PX: f32 = 164.0;
const DROPDOWN_MENU_PAD_PX: f32 = 6.0;
const MENU_ITEM_FONT_SIZE_PX: f32 = 14.0;

const ICON_BUTTON_WIDTH_PX: f32 = 42.0;
const TRANSPORT_BTN_WIDTH_PX: f32 = 36.0;
const ICON_BUTTON_HEIGHT_PX: f32 = 36.0;
pub(super) const ICON_BUTTON_RADIUS_PX: f32 = 5.0;
const ICON_SIZE_PX: f32 = 14.5;
const TRANSPORT_ICON_SIZE_PX: f32 = 13.5;
const BUTTON_CAPTION_FONT_SIZE_PX: f32 = 8.2;
const BUTTON_CAPTION_ROW_GAP_PX: f32 = 1.5;
const CHEVRON_ICON_SIZE_PX: f32 = 13.0;
const CHEVRON_BTN_SIZE_PX: f32 = 28.0;
const GROUP_COL_GAP_PX: f32 = 4.0;
const DIVIDER_WIDTH_PX: f32 = 1.0;
const DIVIDER_HEIGHT_PX: f32 = 22.0;
const DIVIDER_MARGIN_X_PX: f32 = 1.0;

const OLED_READOUT_RADIUS_PX: f32 = 3.5;

const LOOP_BEAT_READOUT_WIDTH_PX: f32 = 36.0;
const DEFAULT_LOOP_BEAT_TEXT: &str = "1.1";

const BPM_BUTTON_PADDING: f32 = 4.0;
const BPM_DISPLAY_FIXED_WIDTH: f32 = 50.0;
const BPM_DISPLAY_MIN_WIDTH: f32 = 42.0;
const DEFAULT_BPM_TEXT: &str = "120.0";

pub(super) const TOP_PANEL_BG: Color = Theme::LIGHT_TOP_BAR_BG;
pub(super) const TOP_PANEL_HAIRLINE: Color = Theme::CHASSIS_BORDER;
const DROPDOWN_MENU_BG: Color = Theme::CHASSIS_ALUMINUM;
pub(super) const ICON_BTN_IDLE_BG: Color = Theme::CHASSIS_KEYCAP;
pub(super) const PLAY_ACTIVE_BG: Color = Color::srgba(0.0, 0.62, 0.38, 0.18);
pub(super) const PLAY_ACTIVE_HOVER_BG: Color = Color::srgba(0.0, 0.62, 0.38, 0.28);
pub(super) const PLAY_ACTIVE_ICON: Color = Theme::TE_GREEN;
pub(super) const LOOP_ACTIVE_BG: Color = Color::srgba(0.86, 0.62, 0.22, 0.20);
pub(super) const LOOP_ACTIVE_HOVER_BG: Color = Color::srgba(0.86, 0.62, 0.22, 0.30);
pub(super) const LOOP_ACTIVE_ICON: Color = Color::srgb(0.92, 0.68, 0.26);
pub(super) const KEYBOARD_ACTIVE_BG: Color = Color::srgba(0.84, 0.60, 0.22, 0.20);
pub(super) const KEYBOARD_ACTIVE_HOVER_BG: Color = Color::srgba(0.84, 0.60, 0.22, 0.30);
pub(super) const KEYBOARD_ACTIVE_ICON_DARK: Color = Color::srgb(0.95, 0.76, 0.38);
pub(super) const KEYBOARD_ACTIVE_ICON_LIGHT: Color = Color::srgb(0.64, 0.40, 0.06);
pub(super) const CABLE_MINIMAL_ACTIVE_BG: Color = Color::srgba(0.10, 0.38, 0.96, 0.16);
pub(super) const CABLE_MINIMAL_HOVER_BG: Color = Color::srgba(0.10, 0.38, 0.96, 0.25);
pub(super) const CABLE_MINIMAL_ICON: Color = Theme::WIRE_CONTROL;

/// Confirmation timeout for destructive Clear/New action (seconds).
pub(super) const CLEAR_CONFIRM_TIMEOUT_SECS: f64 = 2.0;

#[derive(Component, Debug)]
pub struct RenderProgressText;

/// Tracks whether the user has initiated a Clear/New confirmation.
#[derive(Resource, Default, Debug)]
pub struct ClearConfirmState {
    pub pending_since: Option<f64>,
}

#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TopPanelHoverButton;

#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TopPanelMenuEntry;

#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TransportPlayPauseButton;

#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TransportPlayPauseIcon;

#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TransportLoopButton;

#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TransportLoopIcon;

#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TransportLoopBeatText;

#[derive(Component, Debug)]
pub struct FileMenuButton;
#[derive(Component, Debug)]
pub struct EditMenuButton;
#[derive(Component, Debug)]
pub struct PresetsMenuButton;
#[derive(Component, Debug)]
pub struct AddModuleMenuButton;
/// Top-bar button toggling marquee multi-node selection (`CanvasToolMode::BoxSelect`, shortcut `B`).
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SelectToolButton;
/// Icon entity inside [`SelectToolButton`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SelectToolIcon;
/// Top-bar button cycling cable routing/visibility (`CableViewMode`, shortcut `C`).
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct CableModeButton;
/// Icon entity inside [`CableModeButton`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct CableModeIcon;
/// Top-bar button toggling optional Light/Dark finish (`WorkspaceThemeMode`, shortcut `Ctrl+T`).
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct ThemeToggleButton;
/// Icon entity inside [`ThemeToggleButton`] (`ThemeMoon` in Light, `ThemeSun` in Dark).
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct ThemeToggleIcon;
#[derive(Component, Debug)]
pub struct EditMenu;
#[derive(Component, Debug)]
pub struct EditMenuItemUndo;
#[derive(Component, Debug)]
pub struct EditMenuItemRedo;
#[derive(Component, Debug)]
pub struct FileMenu;
#[derive(Component, Debug)]
pub struct FileMenuItemSave;
#[derive(Component, Debug)]
pub struct FileMenuItemCollectAndSave;
#[derive(Component, Debug)]
pub struct FileMenuItemLoad;
#[derive(Component, Debug)]
pub struct FileMenuItemExport;
#[derive(Component, Debug)]
pub struct FileMenuItemClear;
#[derive(Component, Debug)]
pub struct ClearButtonText;
#[derive(Component, Debug)]
pub struct BpmIncreaseButton;
#[derive(Component, Debug)]
pub struct BpmDecreaseButton;
#[derive(Component, Debug)]
pub struct BpmDisplay;
/// Outer OLED bezel of [`BpmDisplay`] highlighted when direct numeric BPM typing is active.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct BpmDisplayBox;
/// Group row inside [`TopPanel`] expanding to `width: 100%` + `SpaceBetween` on mobile portrait.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TopPanelRowGroup;

/// Root marker for the Top Panel HUD container.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TopPanel;

fn spawn_menu_item(
    menu: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    label: &str,
    marker: impl Component,
) {
    menu.spawn((
        Button,
        top_panel_node(Node {
            width: Val::Percent(100.0),
            padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
            margin: UiRect::bottom(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(4.0)),
            justify_content: JustifyContent::Start,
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
    ))
    .with_children(|btn| {
        btn.spawn((
            Text::new(label),
            top_panel_font(font, MENU_ITEM_FONT_SIZE_PX),
            TextColor(Theme::INK_PRIMARY),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ));
    });
}

fn spawn_clear_menu_item(menu: &mut ChildSpawnerCommands, font: &Handle<Font>) {
    menu.spawn((
        Button,
        top_panel_node(Node {
            width: Val::Percent(100.0),
            padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
            margin: UiRect::bottom(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(4.0)),
            justify_content: JustifyContent::Start,
            ..default()
        }),
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
        BackgroundColor(Color::NONE),
        TopPanelMenuEntry,
        FileMenuItemClear,
    ))
    .with_children(|btn| {
        btn.spawn((
            Text::new("Clear / New"),
            top_panel_font(font, MENU_ITEM_FONT_SIZE_PX),
            TextColor(Theme::INK_PRIMARY),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            ClearButtonText,
        ));
    });
}

fn build_render_progress_text(parent: &mut ChildSpawnerCommands, font: &Handle<Font>) {
    parent.spawn((
        Text::new(""),
        top_panel_font(font, MENU_ITEM_FONT_SIZE_PX),
        TextColor(Theme::INK_SECONDARY),
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
        top_panel_node(Node {
            display: Display::None,
            margin: UiRect::ZERO,
            ..default()
        }),
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
        RenderProgressText,
    ));
}

#[derive(Component, Debug, Default, Clone, Copy)]
struct NoExtraIconMarker;

/// Marker for inline vertical group dividers hidden automatically when `TopPanel` wraps on portrait.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct TopPanelDivider;

fn spawn_top_bar_divider(parent: &mut ChildSpawnerCommands) {
    parent.spawn((
        TopPanelDivider,
        top_panel_node(Node {
            width: Val::Px(DIVIDER_WIDTH_PX),
            height: Val::Px(DIVIDER_HEIGHT_PX),
            margin: UiRect::horizontal(Val::Px(DIVIDER_MARGIN_X_PX)),
            flex_shrink: 0.0,
            ..default()
        }),
        BackgroundColor(Theme::CHASSIS_SEAM),
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));
}

fn spawn_top_bar_button(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    icon: SvgIconKind,
    label: &str,
    tooltip: TopPanelTooltipKind,
    marker: impl Component,
) {
    spawn_top_bar_button_with_icon(
        parent,
        font,
        icon,
        label,
        tooltip,
        marker,
        NoExtraIconMarker,
    );
}

fn spawn_top_bar_button_with_icon(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    icon: SvgIconKind,
    label: &str,
    tooltip: TopPanelTooltipKind,
    marker: impl Component,
    icon_marker: impl Component,
) {
    parent
        .spawn((
            Button,
            top_panel_node(Node {
                width: Val::Px(ICON_BUTTON_WIDTH_PX),
                height: Val::Px(ICON_BUTTON_HEIGHT_PX),
                padding: UiRect::horizontal(Val::Px(4.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(BUTTON_CAPTION_ROW_GAP_PX),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(Val::Px(ICON_BUTTON_RADIUS_PX)),
                ..default()
            }),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            BackgroundColor(ICON_BTN_IDLE_BG),
            TopPanelHoverButton,
            tooltip,
            marker,
        ))
        .with_children(|btn| {
            let icon_ent = spawn_svg_icon(btn, icon, ICON_SIZE_PX, Theme::INK_PRIMARY);
            btn.commands().entity(icon_ent).insert((
                bevy::camera::visibility::RenderLayers::layer(1),
                TopPanelBaseNode::square(ICON_SIZE_PX),
                icon_marker,
            ));
            spawn_button_caption(btn, font, label);
        });
}

fn spawn_button_caption(btn: &mut ChildSpawnerCommands, font: &Handle<Font>, label: &str) {
    btn.spawn((
        Text::new(label),
        top_panel_font(font, BUTTON_CAPTION_FONT_SIZE_PX),
        TextLayout::new(Justify::Center, LineBreak::NoWrap).with_no_wrap(),
        TextColor(Theme::INK_SECONDARY),
        top_panel_node(Node {
            width: Val::Auto,
            flex_shrink: 0.0,
            ..default()
        }),
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
    ));
}

fn spawn_sr_label(btn: &mut ChildSpawnerCommands, font: &Handle<Font>, label: &str) {
    btn.spawn((
        Text::new(label),
        TextFont {
            font: bevy::text::FontSource::Handle(font.clone()),
            font_size: bevy::text::FontSize::Px(1.0),
            ..Default::default()
        },
        TextColor(Color::NONE),
        Node {
            width: Val::Px(0.0),
            height: Val::Px(0.0),
            overflow: bevy::ui::Overflow::clip(),
            ..default()
        },
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
    ));
}

fn build_file_menu_section(parent: &mut ChildSpawnerCommands, font: &Handle<Font>) {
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
                    Interaction::default(),
                    FileMenu,
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .with_children(|menu| {
                    spawn_menu_item(menu, font, "Save to Presets", FileMenuItemSave);
                    spawn_menu_item(menu, font, "Saved Presets...", FileMenuItemLoad);
                    #[cfg(not(target_os = "android"))]
                    spawn_menu_item(menu, font, "Import Patch...", FileMenuItemImport);
                    #[cfg(target_arch = "wasm32")]
                    spawn_menu_item(menu, font, "Download Patch", FileMenuItemCollectAndSave);
                    #[cfg(target_os = "android")]
                    spawn_menu_item(menu, font, "Export Patch", FileMenuItemCollectAndSave);
                    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
                    spawn_menu_item(menu, font, "Collect All & Save", FileMenuItemCollectAndSave);
                    spawn_menu_item(menu, font, "Export Audio...", FileMenuItemExport);
                    spawn_clear_menu_item(menu, font);
                });
        });
}

fn build_edit_menu_section(parent: &mut ChildSpawnerCommands, font: &Handle<Font>) {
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
                    Interaction::default(),
                    EditMenu,
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .with_children(|menu| {
                    spawn_menu_item(menu, font, "Undo", EditMenuItemUndo);
                    spawn_menu_item(menu, font, "Redo", EditMenuItemRedo);
                    spawn_menu_item(menu, font, "Fit Patch", EditMenuItemFit);
                });
        });
}

fn build_presets_menu_section(parent: &mut ChildSpawnerCommands, font: &Handle<Font>) {
    parent
        .spawn((
            TopPanelRowGroup,
            top_panel_node(Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::NoWrap,
                align_items: AlignItems::Center,
                column_gap: Val::Px(GROUP_COL_GAP_PX),
                row_gap: Val::Px(GROUP_COL_GAP_PX),
                ..default()
            }),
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
                SvgIconKind::FolderFiles,
                "Files",
                TopPanelTooltipKind::FilesBrowser,
                crate::ui::file_browser::FilesToggleButton,
            );
            spawn_top_bar_button(
                menu_root,
                font,
                SvgIconKind::PlusModule,
                "Add",
                TopPanelTooltipKind::AddModule,
                AddModuleMenuButton,
            );
            spawn_top_bar_button(
                menu_root,
                font,
                SvgIconKind::PianoKeys,
                "Keys",
                TopPanelTooltipKind::Keyboard,
                crate::ui::widgets::keyboard::KeyboardToggleButton,
            );
            spawn_top_bar_button(
                menu_root,
                font,
                SvgIconKind::SlidersPresets,
                "Presets",
                TopPanelTooltipKind::Presets,
                PresetsMenuButton,
            );
            spawn_top_bar_divider(menu_root);
            spawn_top_bar_button_with_icon(
                menu_root,
                font,
                SvgIconKind::SelectBox,
                "Select",
                TopPanelTooltipKind::SelectTool,
                SelectToolButton,
                SelectToolIcon,
            );
            spawn_top_bar_button_with_icon(
                menu_root,
                font,
                SvgIconKind::CableRoute,
                "Cables",
                TopPanelTooltipKind::CableMode,
                CableModeButton,
                CableModeIcon,
            );
            spawn_top_bar_button(
                menu_root,
                font,
                SvgIconKind::HelpQuestion,
                "Guide",
                TopPanelTooltipKind::HelpGuide,
                HelpGuideButton,
            );
        });
}

fn spawn_transport_icon_button(
    row: &mut ChildSpawnerCommands,
    main_font: &Handle<Font>,
    icon: SvgIconKind,
    sr_label: &str,
    tooltip: TopPanelTooltipKind,
    btn_marker: impl Component,
    icon_marker: impl Component,
) {
    row.spawn((
        Button,
        top_panel_node(Node {
            min_width: Val::Px(TRANSPORT_BTN_WIDTH_PX),
            height: Val::Px(ICON_BUTTON_HEIGHT_PX),
            padding: UiRect::horizontal(Val::Px(3.5)),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(BUTTON_CAPTION_ROW_GAP_PX),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border_radius: BorderRadius::all(Val::Px(ICON_BUTTON_RADIUS_PX)),
            ..default()
        }),
        BackgroundColor(ICON_BTN_IDLE_BG),
        tooltip,
        btn_marker,
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ))
    .with_children(|btn| {
        let icon_ent = spawn_svg_icon(btn, icon, TRANSPORT_ICON_SIZE_PX, Theme::INK_PRIMARY);
        btn.commands().entity(icon_ent).insert((
            bevy::camera::visibility::RenderLayers::layer(1),
            TopPanelBaseNode::square(TRANSPORT_ICON_SIZE_PX),
            icon_marker,
        ));
        spawn_button_caption(btn, main_font, sr_label);
    });
}

fn build_transport_controls_section(
    parent: &mut ChildSpawnerCommands,
    main_font: &Handle<Font>,
    mono_font: &Handle<Font>,
) {
    parent
        .spawn((
            top_panel_node(Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                column_gap: Val::Px(GROUP_COL_GAP_PX),
                row_gap: Val::Px(GROUP_COL_GAP_PX),
                ..default()
            }),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|row| {
            let reel_ent = crate::ui::widgets::tona_reel::spawn_tona_reel_widget(
                row,
                24.0,
                false,
                Some(bevy::camera::visibility::RenderLayers::layer(1)),
            );
            row.commands()
                .entity(reel_ent)
                .insert(TopPanelBaseNode::square(24.0));
            spawn_transport_icon_button(
                row,
                main_font,
                SvgIconKind::PlayTriangle,
                "Play",
                TopPanelTooltipKind::PlayPause,
                TransportPlayPauseButton,
                TransportPlayPauseIcon,
            );
            spawn_transport_icon_button(
                row,
                main_font,
                SvgIconKind::LoopArrows,
                "Loop",
                TopPanelTooltipKind::Loop,
                TransportLoopButton,
                TransportLoopIcon,
            );
            // Clickable Bar.Beat readout + `Bar` sub-caption (click rewinds to 1.1!)
            row.spawn((
                Button,
                top_panel_node(Node {
                    height: Val::Px(ICON_BUTTON_HEIGHT_PX),
                    padding: UiRect::horizontal(Val::Px(3.5)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(BUTTON_CAPTION_ROW_GAP_PX),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border_radius: BorderRadius::all(Val::Px(ICON_BUTTON_RADIUS_PX)),
                    ..default()
                }),
                BackgroundColor(ICON_BTN_IDLE_BG),
                TopPanelHoverButton,
                TopPanelTooltipKind::BeatPosition,
                TransportBeatRewindButton,
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .with_children(|btn| {
                btn.spawn((
                    top_panel_node(Node {
                        width: Val::Px(LOOP_BEAT_READOUT_WIDTH_PX),
                        padding: UiRect::axes(Val::Px(3.0), Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(OLED_READOUT_RADIUS_PX)),
                        flex_shrink: 0.0,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    }),
                    BackgroundColor(Theme::OLED_BG),
                    crate::ui::theme::FixedThemeSurface,
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                ))
                .with_children(|oled| {
                    oled.spawn((
                        Text::new(DEFAULT_LOOP_BEAT_TEXT),
                        top_panel_font(mono_font, 11.2),
                        TextLayout::new(Justify::Center, LineBreak::NoWrap).with_no_wrap(),
                        TextColor(Theme::TEXT_PRIMARY),
                        crate::ui::theme::FixedThemeSurface,
                        top_panel_node(Node {
                            width: Val::Auto,
                            flex_shrink: 0.0,
                            ..default()
                        }),
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                        TransportLoopBeatText,
                    ));
                });
                spawn_button_caption(btn, main_font, "Bar");
            });
        });
}

fn build_bpm_controls_section(
    parent: &mut ChildSpawnerCommands,
    main_font: &Handle<Font>,
    mono_font: &Handle<Font>,
) {
    parent
        .spawn((
            top_panel_node(Node {
                align_items: AlignItems::Center,
                column_gap: Val::Px(2.0),
                ..default()
            }),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|bpm_container| {
            spawn_bpm_arrow_button(bpm_container, "<", main_font, BpmDecreaseButton);
            spawn_bpm_display(bpm_container, main_font, mono_font);
            spawn_bpm_arrow_button(bpm_container, ">", main_font, BpmIncreaseButton);
        });
}

fn spawn_bpm_arrow_button(
    parent: &mut ChildSpawnerCommands,
    label: &str,
    font: &Handle<Font>,
    marker: impl Component,
) {
    let (icon_kind, tooltip) = if label == "<" {
        (SvgIconKind::ChevronLeft, TopPanelTooltipKind::BpmDown)
    } else {
        (SvgIconKind::ChevronRight, TopPanelTooltipKind::BpmUp)
    };
    parent
        .spawn((
            Button,
            top_panel_node(Node {
                min_width: Val::Px(CHEVRON_BTN_SIZE_PX),
                min_height: Val::Px(CHEVRON_BTN_SIZE_PX),
                padding: UiRect::all(Val::Px(BPM_BUTTON_PADDING)),
                border_radius: BorderRadius::all(Val::Px(4.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            }),
            BackgroundColor(Color::NONE),
            TopPanelMenuEntry,
            tooltip,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            marker,
        ))
        .with_children(|btn| {
            let icon_ent = spawn_svg_icon(btn, icon_kind, CHEVRON_ICON_SIZE_PX, Theme::INK_PRIMARY);
            btn.commands().entity(icon_ent).insert((
                bevy::camera::visibility::RenderLayers::layer(1),
                TopPanelBaseNode::square(CHEVRON_ICON_SIZE_PX),
            ));
            spawn_sr_label(btn, font, label);
        });
}

fn spawn_bpm_display(
    parent: &mut ChildSpawnerCommands,
    main_font: &Handle<Font>,
    mono_font: &Handle<Font>,
) {
    parent
        .spawn((
            top_panel_node(Node {
                height: Val::Px(ICON_BUTTON_HEIGHT_PX),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(1.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            }),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|col| {
            col.spawn((
                BpmDisplayBox,
                top_panel_node(Node {
                    width: Val::Px(BPM_DISPLAY_FIXED_WIDTH + 4.0),
                    min_width: Val::Px(BPM_DISPLAY_MIN_WIDTH),
                    padding: UiRect::axes(Val::Px(4.0), Val::Px(1.5)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(OLED_READOUT_RADIUS_PX)),
                    flex_shrink: 0.0,
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                }),
                BackgroundColor(Theme::OLED_BG),
                BorderColor::from(Theme::OLED_BORDER),
                crate::ui::theme::FixedThemeSurface,
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ))
            .with_children(|oled| {
                oled.spawn((
                    Button,
                    Text::new(DEFAULT_BPM_TEXT),
                    top_panel_font(mono_font, 12.2),
                    TextLayout::new(Justify::Center, LineBreak::NoWrap).with_no_wrap(),
                    TextColor(Theme::TEXT_PRIMARY),
                    crate::ui::theme::FixedThemeSurface,
                    top_panel_node(Node {
                        width: Val::Auto,
                        flex_shrink: 0.0,
                        ..default()
                    }),
                    Interaction::default(),
                    TopPanelTooltipKind::BpmDisplay,
                    BpmDisplay,
                ));
            });
            spawn_button_caption(col, main_font, "BPM");
        });
}

/// Sets up the Top Panel UI (1 horizontal row on Desktop/Landscape; 2 evenly spaced rows on Portrait).
pub fn setup_top_panel(mut commands: Commands, asset_server: Res<AssetServer>) {
    let main_font = asset_server.load(Theme::font_main());
    let mono_font = asset_server.load(Theme::font_mono());

    commands
        .spawn((
            TopPanel,
            top_panel_node(Node {
                position_type: PositionType::Absolute,
                right: Val::Px(TOP_PANEL_EDGE_OFFSET_PX),
                top: Val::Px(TOP_PANEL_EDGE_OFFSET_PX),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::NoWrap,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(TOP_PANEL_COL_GAP_PX),
                row_gap: Val::Px(5.0),
                padding: UiRect::axes(Val::Px(TOP_PANEL_PAD_X_PX), Val::Px(TOP_PANEL_PAD_Y_PX)),
                border: UiRect::all(Val::Px(TOP_PANEL_BORDER_PX)),
                border_radius: BorderRadius::all(Val::Px(TOP_PANEL_RADIUS_PX)),
                align_items: AlignItems::Center,
                ..default()
            }),
            BackgroundColor(TOP_PANEL_BG),
            BorderColor::from(TOP_PANEL_HAIRLINE),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            bevy::camera::visibility::RenderLayers::layer(1),
            GlobalZIndex(TOP_PANEL_Z_INDEX),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|parent| {
            build_render_progress_text(parent, &main_font);
            // Row 1 (Transport, Bar, BPM, File, Edit)
            parent
                .spawn((
                    TopPanelRowGroup,
                    top_panel_node(Node {
                        flex_direction: FlexDirection::Row,
                        flex_wrap: FlexWrap::NoWrap,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(GROUP_COL_GAP_PX),
                        ..default()
                    }),
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .with_children(|row1| {
                    build_transport_controls_section(row1, &main_font, &mono_font);
                    spawn_top_bar_divider(row1);
                    build_bpm_controls_section(row1, &main_font, &mono_font);
                    spawn_top_bar_divider(row1);
                    build_file_menu_section(row1, &main_font);
                    build_edit_menu_section(row1, &main_font);
                });
            spawn_top_bar_divider(parent);
            // Row 2 on Portrait / right group on Desktop (Files, Add, Keys, Presets, Select, Cables, Theme, Guide)
            build_presets_menu_section(parent, &main_font);
        });
    spawn_top_panel_tooltip(&mut commands, &mono_font);
}

/// Plugin for `TopPanel` menu, transport, BPM, and render-progress HUD systems.
#[derive(Debug)]
pub struct TopPanelPlugin;

impl Plugin for TopPanelPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ClearConfirmState>()
            .init_resource::<BpmDirectEditState>()
            .add_message::<crate::audio::persistence::ExportEvent>()
            .add_message::<crate::audio::persistence::ExportStemsEvent>()
            .add_systems(Startup, setup_top_panel)
            .add_systems(
                Update,
                (
                    handle_top_panel_interactions,
                    handle_top_panel_guide_and_utility_actions.after(handle_top_panel_interactions),
                    handle_export_modal_interactions.after(handle_top_panel_interactions),
                    sync_top_panel_transport_hud.after(handle_top_panel_interactions),
                    update_top_panel_hover_visuals,
                    sync_top_panel_tooltip.after(handle_top_panel_interactions),
                    update_render_progress,
                ),
            )
            .add_systems(
                PostUpdate,
                sync_top_panel_hud_scale.before(bevy::ui::UiSystems::Layout),
            );
    }
}
