//! Machined anodized-aluminum, zoom-invariant Preset Library modal overlay.

pub mod hud_scale;
mod interactions;
#[cfg(feature = "std")]
mod saved_cards;

use bevy::{ecs::world::CommandQueue, prelude::*};
pub use hud_scale::{
    HUD_UI_SCALE_MAX, HUD_UI_SCALE_MIN, LibraryBaseContentHeight, LibraryBaseFont, LibraryBaseNode,
    LibraryHudScaleState, LibraryScrollBaseHeight, ModalHudBaseFont, ModalHudBaseNode,
    inverse_hud_scale, modal_hud_font, modal_hud_node, modal_hud_scroll_content, scale_ui_rect,
    scale_val_px, scaled_node_px, sync_library_browser_hud_scale, sync_modal_hud_scale,
};
use hud_scale::{lib_font, lib_node};
pub use interactions::{
    LibraryBrowserInteractionParams, handle_library_browser_interactions,
    handle_library_browser_search_input,
};
#[cfg(feature = "std")]
pub use saved_cards::{
    DeleteSavedPresetButton, DownloadSavedPresetButton, EmptySavedPresetsHint, ImportPresetButton,
    LibraryGridCard, LibrarySavedPresetItem, SaveCurrentPresetButton, handle_library_saved_presets,
};
use vut::{Button, Interaction};

use crate::ui::{
    library::Preset,
    theme::Theme,
    widgets::scroll_container::{ScrollContainer, ScrollThumb},
};

/// Global Z-index for `LibraryBrowserModal` (above `ContextMenu` 260/270, below `DocModal` 310 & `FileSelector` 320).
pub const MODAL_Z_INDEX: i32 = 300;

const MODAL_OVERLAY_BG: Color = Color::srgba(0.10, 0.12, 0.15, 0.42);
pub(super) const BROWSER_WINDOW_WIDTH: f32 = 820.0;
pub(super) const BROWSER_MAX_SCREEN_HEIGHT: f32 = 860.0;
pub(super) const BROWSER_VIEWPORT_WIDTH_RATIO: f32 = 0.92;
pub(super) const BROWSER_VIEWPORT_HEIGHT_RATIO: f32 = 0.88;
const DEFAULT_INITIAL_WINDOW_HEIGHT: f32 = 640.0;
pub(super) const BROWSER_PADDING: f32 = 22.0;
const BROWSER_BORDER_PX: f32 = 1.5;
const BROWSER_BORDER_RADIUS: f32 = 8.0;
const BROWSER_WINDOW_BG: Color = Theme::CHASSIS_ALUMINUM;
const BROWSER_SUBTLE_HAIRLINE: Color = Theme::CHASSIS_BORDER;

const HEADER_MARGIN_BOTTOM: f32 = 14.0;
const HEADER_TITLE_FONT_SIZE: f32 = 22.0;
const HEADER_COUNT_FONT_SIZE: f32 = 12.0;
const CLOSE_BUTTON_SIZE: f32 = 32.0;
const CLOSE_BUTTON_RADIUS: f32 = 6.0;
pub(super) const CLOSE_BTN_BG_REST: Color = Color::NONE;
pub(super) const CLOSE_BTN_BG_HOVER: Color = Theme::CHASSIS_KEYCAP_HOVER;

const SEARCH_BAR_HEIGHT: f32 = 36.0;
const SEARCH_BAR_MARGIN_BOTTOM: f32 = 12.0;
const SEARCH_BAR_BORDER_PX: f32 = 1.5;
const SEARCH_BAR_RADIUS: f32 = 6.0;
const SEARCH_FONT_SIZE: f32 = 13.0;
const SEARCH_CLEAR_FONT_SIZE: f32 = 11.0;
pub(super) const SEARCH_PLACEHOLDER: &str = "Search presets...";
pub(super) const SEARCH_BG_REST: Color = Color::srgb(0.88, 0.88, 0.865);
pub(super) const SEARCH_BG_FOCUS: Color = Color::WHITE;
pub(super) const SEARCH_BORDER_REST: Color = Theme::CHASSIS_SEAM;
pub(super) const SEARCH_BORDER_FOCUS: Color = Theme::ACCENT_PRIMARY;
const SEARCH_CLEAR_BG_REST: Color = Theme::CHASSIS_KEYCAP;

const FILTERS_MARGIN_BOTTOM: f32 = 14.0;
const CHIP_FONT_SIZE: f32 = 12.0;
const CHIP_PAD_X: f32 = 11.0;
const CHIP_PAD_Y: f32 = 5.0;
const CHIP_RADIUS: f32 = 5.0;
pub(super) const CHIP_REST_BG: Color = Color::NONE;
pub(super) const CHIP_HOVER_BG: Color = Theme::CHASSIS_KEYCAP_HOVER;
pub(super) const CHIP_ACTIVE_BG: Color = Theme::CHASSIS_KEYCAP_ACTIVE;
pub(super) const CHIP_ACTIVE_TEXT: Color = Color::WHITE;

pub(super) const GRID_COLUMNS: usize = 3;
pub(super) const GRID_GAP: f32 = 12.0;
pub(super) const GRID_PAD_X: f32 = 4.0;
pub(super) const GRID_PAD_Y: f32 = 6.0;
pub(super) const CARD_WIDTH: f32 = 244.0;
pub(super) const CARD_HEIGHT: f32 = 88.0;
const CARD_PADDING_X: f32 = 14.0;
const CARD_PADDING_Y: f32 = 12.0;
const CARD_BORDER_RADIUS: f32 = 6.0;
const CARD_NAME_FONT_SIZE: f32 = 15.0;
const CARD_SUBTITLE_FONT_SIZE: f32 = 11.5;
const CARD_ROW_GAP: f32 = 5.0;
pub(super) const CARD_BG_REST: Color = Color::srgb(0.895, 0.898, 0.882);
pub(super) const CARD_BG_HOVER: Color = Color::WHITE;
pub(super) const CARD_BG_PRESSED: Color = Color::srgb(0.84, 0.85, 0.83);
pub(super) const CARD_SUBTITLE_COLOR: Color = Theme::INK_SECONDARY;

const SCROLL_THUMB_WIDTH_PX: f32 = 3.5;
const SCROLL_THUMB_HEIGHT_PX: f32 = 48.0;
const SCROLL_THUMB_RIGHT_PX: f32 = 1.0;
const SCROLL_THUMB_RADIUS_PX: f32 = 2.0;
const SCROLL_THUMB_COLOR: Color = Color::srgba(0.30, 0.33, 0.38, 0.38);

#[derive(Component, Debug)]
pub struct LibraryBrowserModal;

/// Marker component for the centered Preset Library dialog window inside `LibraryBrowserModal`
/// (used for backdrop click detection and scaling).
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct LibraryBrowserWindow;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveCategoryFilter(pub PresetCategoryFilter);

#[derive(Component, Debug, Clone, PartialEq, Eq, Default)]
pub struct LibrarySearchQuery(pub String);

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LibrarySearchFocus(pub bool);

#[derive(Component, Debug)]
pub struct LibrarySearchInput;

#[derive(Component, Debug)]
pub struct LibrarySearchText;

#[derive(Component, Debug)]
pub struct LibrarySearchClearButton;

#[derive(Component, Debug)]
pub struct CloseLibraryButton;

/// Header button toggling expanded full-workspace large-card view in `Preset Library`.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct ExpandLibraryButton;

/// SVG icon inside [`ExpandLibraryButton`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct ExpandLibraryIcon;

/// Persistent size state for `Preset Library` (`false` = standard, `true` = expanded large-card).
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct LibrarySizeState {
    pub expanded: bool,
}

#[derive(Component, Debug)]
pub struct LibraryPresetItem(pub Preset);

#[derive(Component, Debug)]
pub struct LibraryCardTitle;

#[derive(Component, Debug)]
pub struct LibraryPresetsScrollArea;

#[derive(Component, Debug)]
pub struct LibraryPresetCountBadge;

#[derive(Component, Debug)]
pub struct LibraryCardCategoryBadge;

#[derive(Component, Debug)]
pub struct LibraryPresetsGridContainer;

/// All factory presets displayed in the library browser.
pub const LIBRARY_PRESETS: &[Preset] = Preset::ALL_PRESETS;

/// Computes the baseline vertical content height of the preset card grid for `cols` columns.
#[must_use]
pub(super) const fn presets_grid_content_height_for_cols(item_count: usize, cols: usize) -> f32 {
    if item_count == 0 {
        return 2.0 * GRID_PAD_Y;
    }
    let safe_cols = if cols == 0 { 1 } else { cols };
    let rows = item_count.div_ceil(safe_cols);
    (rows as f32) * CARD_HEIGHT + ((rows.saturating_sub(1)) as f32) * GRID_GAP + 2.0 * GRID_PAD_Y
}

/// Computes the baseline vertical content height of the preset card grid including vertical padding.
#[must_use]
pub const fn presets_grid_content_height(item_count: usize) -> f32 {
    presets_grid_content_height_for_cols(item_count, GRID_COLUMNS)
}

/// Baseline total height of the unfiltered 3-column preset card grid.
#[cfg(test)]
pub(super) const PRESETS_GRID_CONTENT_HEIGHT: f32 =
    presets_grid_content_height(LIBRARY_PRESETS.len());

/// Category filter for grouping factory and user-saved presets in the library browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PresetCategoryFilter {
    #[default]
    All,
    Saved,
    Modular,
    Synth,
    Bass,
    Ambient,
    FX,
    Showcase,
}

impl PresetCategoryFilter {
    pub const ALL: [Self; 8] = [
        Self::All,
        Self::Saved,
        Self::Modular,
        Self::Synth,
        Self::Bass,
        Self::Ambient,
        Self::FX,
        Self::Showcase,
    ];

    #[must_use]
    pub const fn accent_color(&self) -> Color {
        match self {
            Self::All | Self::Saved => Theme::ACCENT_PRIMARY,
            Self::Modular => Color::srgb(0.45, 0.80, 0.90),
            Self::Synth => Color::srgb(0.96, 0.56, 0.22),
            Self::Bass => Color::srgb(0.95, 0.72, 0.26),
            Self::Ambient => Color::srgb(0.68, 0.54, 0.88),
            Self::FX => Color::srgb(0.36, 0.84, 0.72),
            Self::Showcase => Color::srgb(0.52, 0.64, 0.92),
        }
    }

    #[must_use]
    pub fn for_preset(preset: Preset) -> Self {
        for &filter in &[
            Self::Modular,
            Self::Synth,
            Self::Bass,
            Self::Ambient,
            Self::FX,
            Self::Showcase,
        ] {
            if filter.matches(preset) {
                return filter;
            }
        }
        Self::All
    }

    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Saved => "Saved",
            Self::Modular => "Modular",
            Self::Synth => "Synth",
            Self::Bass => "Bass",
            Self::Ambient => "Ambient",
            Self::FX => "FX & Foley",
            Self::Showcase => "Showcase",
        }
    }

    #[must_use]
    pub fn matches(&self, preset: Preset) -> bool {
        let cat = preset.category();
        match self {
            Self::All => true,
            Self::Saved => false,
            Self::Modular => {
                cat.contains("Modular")
                    || cat.contains("Eurorack")
                    || cat.contains("Full Production")
                    || cat.contains("Live Rig")
            }
            Self::Synth => {
                cat.contains("Synth")
                    || cat.contains("Poly")
                    || cat.contains("Arpeggiator")
                    || cat.contains("Physical Modeling")
                    || cat.contains("FM")
                    || cat.contains("Distortion")
            }
            Self::Bass => {
                cat.contains("Bass")
                    || cat.contains("Drums")
                    || cat.contains("Techno")
                    || cat.contains("Euclidean")
            }
            Self::Ambient => {
                cat.contains("Ambient")
                    || cat.contains("Drone")
                    || cat.contains("Pad")
                    || cat.contains("Choral")
                    || cat.contains("Atmosphere")
                    || cat.contains("Nature")
                    || cat.contains("Reverb")
                    || cat.contains("Generative")
            }
            Self::FX => {
                cat.contains("FX")
                    || cat.contains("Foley")
                    || cat.contains("Noise")
                    || cat.contains("Tape")
                    || cat.contains("Vocoder")
                    || cat.contains("Spectral")
                    || cat.contains("Ring Mod")
                    || cat.contains("IDM")
                    || cat.contains("Experimental")
                    || cat.contains("Soundscape")
            }
            Self::Showcase => {
                cat.contains("Showcase")
                    || cat.contains("Test")
                    || cat.contains("Suite")
                    || cat.contains("Instrument")
                    || cat.contains("Utilities")
                    || cat.contains("MIDI")
                    || cat.contains("Clips")
                    || cat.contains("Host")
                    || cat.contains("Diagnostics")
                    || cat.contains("Initialize")
            }
        }
    }
}

#[derive(Component, Debug)]
pub struct LibraryCategoryFilterButton(pub PresetCategoryFilter);

/// Spawns borderless monochrome category filter tabs with warm amber strictly on the active filter.
fn spawn_category_filters(
    parent: &mut ChildSpawnerCommands,
    font_main: &Handle<Font>,
    active_filter: PresetCategoryFilter,
    inv_scale: f32,
) {
    parent
        .spawn((lib_node(
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(4.0),
                row_gap: Val::Px(4.0),
                margin: UiRect::bottom(Val::Px(FILTERS_MARGIN_BOTTOM)),
                flex_wrap: FlexWrap::Wrap,
                ..default()
            },
            inv_scale,
        ),))
        .with_children(|row| {
            for filter in PresetCategoryFilter::ALL {
                let is_active = filter == active_filter;
                let bg_color = if is_active {
                    CHIP_ACTIVE_BG
                } else {
                    CHIP_REST_BG
                };
                let text_color = if is_active {
                    CHIP_ACTIVE_TEXT
                } else {
                    Theme::INK_SECONDARY
                };

                row.spawn((
                    Button,
                    lib_node(
                        Node {
                            padding: UiRect::axes(Val::Px(CHIP_PAD_X), Val::Px(CHIP_PAD_Y)),
                            border_radius: BorderRadius::all(Val::Px(CHIP_RADIUS)),
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::Center,
                            ..default()
                        },
                        inv_scale,
                    ),
                    BackgroundColor(bg_color),
                    BorderColor::from(Color::NONE),
                    crate::ui::theme::FixedThemeSurface,
                    LibraryCategoryFilterButton(filter),
                    Interaction::default(),
                ))
                .with_children(|chip| {
                    chip.spawn((
                        Text::new(filter.label()),
                        lib_font(font_main, CHIP_FONT_SIZE, inv_scale),
                        TextColor(text_color),
                        crate::ui::theme::FixedThemeSurface,
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                    ));
                });
            }
        });
}

/// Spawns the crisp inset search input bar.
fn spawn_search_bar(parent: &mut ChildSpawnerCommands, font_mono: &Handle<Font>, inv_scale: f32) {
    parent
        .spawn((
            Button,
            lib_node(
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(SEARCH_BAR_HEIGHT),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    padding: UiRect::axes(Val::Px(12.0), Val::Px(7.0)),
                    margin: UiRect::bottom(Val::Px(SEARCH_BAR_MARGIN_BOTTOM)),
                    border: UiRect::all(Val::Px(SEARCH_BAR_BORDER_PX)),
                    border_radius: BorderRadius::all(Val::Px(SEARCH_BAR_RADIUS)),
                    column_gap: Val::Px(8.0),
                    ..default()
                },
                inv_scale,
            ),
            BackgroundColor(SEARCH_BG_REST),
            BorderColor::from(SEARCH_BORDER_REST),
            crate::ui::theme::FixedThemeSurface,
            LibrarySearchInput,
            Interaction::default(),
        ))
        .with_children(|bar| {
            let glass = crate::ui::widgets::svg_icons::spawn_svg_icon(
                bar,
                crate::ui::widgets::svg_icons::SvgIconKind::SearchGlass,
                14.0 * inv_scale,
                Theme::INK_MUTED,
            );
            bar.commands().entity(glass).insert(LibraryBaseNode(Node {
                width: Val::Px(14.0),
                height: Val::Px(14.0),
                flex_shrink: 0.0,
                ..default()
            }));

            bar.spawn((
                Text::new(SEARCH_PLACEHOLDER),
                lib_font(font_mono, SEARCH_FONT_SIZE, inv_scale),
                TextColor(Theme::INK_MUTED),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                LibrarySearchText,
            ));

            bar.spawn((
                Button,
                lib_node(
                    Node {
                        display: Display::None,
                        margin: UiRect::left(Val::Auto),
                        padding: UiRect::axes(Val::Px(7.0), Val::Px(2.0)),
                        min_height: Val::Px(20.0),
                        flex_shrink: 0.0,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border_radius: BorderRadius::all(Val::Px(4.0)),
                        ..default()
                    },
                    inv_scale,
                ),
                BackgroundColor(SEARCH_CLEAR_BG_REST),
                LibrarySearchClearButton,
                Interaction::default(),
            ))
            .with_children(|btn| {
                btn.spawn((
                    Text::new("Clear"),
                    lib_font(font_mono, SEARCH_CLEAR_FONT_SIZE, inv_scale),
                    TextColor(Theme::INK_PRIMARY),
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                ));
            });
        });
}

/// Spawns the clean header row with title, subtle preset count text, and borderless close button.
fn spawn_browser_header(
    parent: &mut ChildSpawnerCommands,
    font_main: &Handle<Font>,
    font_mono: &Handle<Font>,
    initial_count: usize,
    inv_scale: f32,
) {
    let count_label = if initial_count == 1 {
        "1 preset".to_string()
    } else {
        format!("{initial_count} presets")
    };
    parent
        .spawn((lib_node(
            Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                margin: UiRect::bottom(Val::Px(HEADER_MARGIN_BOTTOM)),
                ..default()
            },
            inv_scale,
        ),))
        .with_children(|header| {
            header
                .spawn((lib_node(
                    Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Baseline,
                        column_gap: Val::Px(10.0),
                        ..default()
                    },
                    inv_scale,
                ),))
                .with_children(|title_row| {
                    title_row.spawn((
                        Text::new("Presets"),
                        TextLayout::new(Justify::Left, LineBreak::NoWrap).with_no_wrap(),
                        lib_font(font_main, HEADER_TITLE_FONT_SIZE, inv_scale),
                        TextColor(Theme::INK_PRIMARY),
                    ));

                    title_row.spawn((
                        Text::new(count_label),
                        TextLayout::new(Justify::Left, LineBreak::NoWrap).with_no_wrap(),
                        lib_font(font_mono, HEADER_COUNT_FONT_SIZE, inv_scale),
                        TextColor(CARD_SUBTITLE_COLOR),
                        LibraryPresetCountBadge,
                    ));
                });

            header
                .spawn(lib_node(
                    Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(6.0),
                        ..default()
                    },
                    inv_scale,
                ))
                .with_children(|actions| {
                    #[cfg(feature = "std")]
                    {
                        saved_cards::spawn_save_current_button(actions, font_main, inv_scale);
                        saved_cards::spawn_import_preset_button(actions, font_main, inv_scale);
                    }
                    actions
                        .spawn((
                            Button,
                            lib_node(
                                Node {
                                    height: Val::Px(CLOSE_BUTTON_SIZE),
                                    padding: UiRect::horizontal(Val::Px(8.0)),
                                    column_gap: Val::Px(5.0),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    border_radius: BorderRadius::all(Val::Px(CLOSE_BUTTON_RADIUS)),
                                    ..default()
                                },
                                inv_scale,
                            ),
                            BackgroundColor(CLOSE_BTN_BG_REST),
                            BorderColor::from(Color::NONE),
                            crate::ui::top_panel::ThemeToggleButton,
                            Interaction::default(),
                        ))
                        .with_children(|btn| {
                            let theme_icon = crate::ui::widgets::svg_icons::spawn_svg_icon(
                                btn,
                                crate::ui::widgets::svg_icons::SvgIconKind::ThemeSun,
                                13.0 * inv_scale,
                                Theme::INK_SECONDARY,
                            );
                            btn.commands().entity(theme_icon).insert((
                                crate::ui::top_panel::ThemeToggleIcon,
                                LibraryBaseNode(Node {
                                    width: Val::Px(13.0),
                                    height: Val::Px(13.0),
                                    flex_shrink: 0.0,
                                    ..default()
                                }),
                            ));
                            btn.spawn((
                                Text::new("Theme"),
                                TextLayout::new(Justify::Left, LineBreak::NoWrap).with_no_wrap(),
                                lib_font(font_main, 11.0, inv_scale),
                                TextColor(Theme::INK_SECONDARY),
                            ));
                        });
                    actions
                        .spawn((
                            Button,
                            lib_node(
                                Node {
                                    width: Val::Px(CLOSE_BUTTON_SIZE),
                                    height: Val::Px(CLOSE_BUTTON_SIZE),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    border_radius: BorderRadius::all(Val::Px(CLOSE_BUTTON_RADIUS)),
                                    ..default()
                                },
                                inv_scale,
                            ),
                            BackgroundColor(CLOSE_BTN_BG_REST),
                            BorderColor::from(Color::NONE),
                            ExpandLibraryButton,
                            Interaction::default(),
                        ))
                        .with_children(|btn| {
                            let exp_icon = crate::ui::widgets::svg_icons::spawn_svg_icon(
                                btn,
                                crate::ui::widgets::svg_icons::SvgIconKind::ExpandCorners,
                                13.0 * inv_scale,
                                Theme::INK_SECONDARY,
                            );
                            btn.commands().entity(exp_icon).insert((
                                ExpandLibraryIcon,
                                LibraryBaseNode(Node {
                                    width: Val::Px(13.0),
                                    height: Val::Px(13.0),
                                    flex_shrink: 0.0,
                                    ..default()
                                }),
                            ));
                        });
                    actions
                        .spawn((
                            Button,
                            lib_node(
                                Node {
                                    width: Val::Px(CLOSE_BUTTON_SIZE),
                                    height: Val::Px(CLOSE_BUTTON_SIZE),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    border_radius: BorderRadius::all(Val::Px(CLOSE_BUTTON_RADIUS)),
                                    ..default()
                                },
                                inv_scale,
                            ),
                            BackgroundColor(CLOSE_BTN_BG_REST),
                            BorderColor::from(Color::NONE),
                            CloseLibraryButton,
                            Interaction::default(),
                        ))
                        .with_children(|btn| {
                            let close_icon = crate::ui::widgets::svg_icons::spawn_svg_icon(
                                btn,
                                crate::ui::widgets::svg_icons::SvgIconKind::CloseX,
                                13.0 * inv_scale,
                                Theme::INK_SECONDARY,
                            );
                            btn.commands()
                                .entity(close_icon)
                                .insert(LibraryBaseNode(Node {
                                    width: Val::Px(13.0),
                                    height: Val::Px(13.0),
                                    flex_shrink: 0.0,
                                    ..default()
                                }));
                        });
                });
        });
}

/// Spawns a tactile aluminum preset card with dark ink title and secondary slate category label.
fn spawn_preset_card(
    grid: &mut ChildSpawnerCommands,
    preset: Preset,
    font_main: &Handle<Font>,
    inv_scale: f32,
    visible: bool,
) {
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
        #[cfg(feature = "std")]
        saved_cards::LibraryGridCard,
        LibraryPresetItem(preset),
    ))
    .with_children(|card| {
        card.spawn((
            Text::new(preset.name()),
            lib_font(font_main, CARD_NAME_FONT_SIZE, inv_scale),
            TextLayout::justify(Justify::Left),
            TextColor(Theme::INK_PRIMARY),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            LibraryCardTitle,
        ));

        card.spawn((
            Node::default(),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            BackgroundColor(Color::NONE),
            BorderColor::from(Color::NONE),
            LibraryCardCategoryBadge,
        ))
        .with_children(|sub| {
            sub.spawn((
                Text::new(preset.category()),
                lib_font(font_main, CARD_SUBTITLE_FONT_SIZE, inv_scale),
                TextLayout::justify(Justify::Left),
                TextColor(CARD_SUBTITLE_COLOR),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));
        });
    });
}

/// Spawns the borderless scrollable preset card grid with a thin vertical scroll thumb.
fn spawn_presets_grid(
    parent: &mut ChildSpawnerCommands,
    font_main: Handle<Font>,
    initial_filter: PresetCategoryFilter,
    #[cfg(feature = "std")] saved_entries: &[crate::audio::persistence::UserSavedPresetMeta],
    inv_scale: f32,
) {
    #[cfg(feature = "std")]
    let saved_vis_count = if matches!(
        initial_filter,
        PresetCategoryFilter::All | PresetCategoryFilter::Saved
    ) {
        saved_entries.len()
    } else {
        0
    };
    #[cfg(not(feature = "std"))]
    let saved_vis_count = 0usize;
    let factory_vis_count = LIBRARY_PRESETS
        .iter()
        .filter(|&&p| initial_filter.matches(p))
        .count();
    let initial_base_h = presets_grid_content_height(saved_vis_count + factory_vis_count);

    parent
        .spawn((
            lib_node(
                Node {
                    width: Val::Percent(100.0),
                    flex_basis: Val::Px(0.0),
                    flex_grow: 1.0,
                    flex_shrink: 1.0,
                    min_height: Val::Px(0.0),
                    flex_direction: FlexDirection::Column,
                    overflow: Overflow::clip_y(),
                    ..default()
                },
                inv_scale,
            ),
            BackgroundColor(Color::NONE),
            ScrollContainer {
                content_height: Some(initial_base_h * inv_scale),
                ..default()
            },
            LibraryScrollBaseHeight(initial_base_h),
            bevy::ui::RelativeCursorPosition::default(),
            Interaction::default(),
            LibraryPresetsScrollArea,
        ))
        .with_children(|scroll_area| {
            scroll_area
                .spawn((
                    lib_node(
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(0.0),
                            top: Val::Px(0.0),
                            width: Val::Percent(100.0),
                            padding: UiRect::axes(Val::Px(GRID_PAD_X), Val::Px(GRID_PAD_Y)),
                            flex_direction: FlexDirection::Row,
                            flex_wrap: FlexWrap::Wrap,
                            column_gap: Val::Px(GRID_GAP),
                            row_gap: Val::Px(GRID_GAP),
                            justify_content: JustifyContent::FlexStart,
                            ..default()
                        },
                        inv_scale,
                    ),
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    LibraryPresetsGridContainer,
                ))
                .with_children(|grid| {
                    #[cfg(feature = "std")]
                    {
                        let show_saved = matches!(
                            initial_filter,
                            PresetCategoryFilter::All | PresetCategoryFilter::Saved
                        );
                        for meta in saved_entries {
                            saved_cards::spawn_saved_preset_card(
                                grid, meta, &font_main, inv_scale, show_saved,
                            );
                        }
                        saved_cards::spawn_empty_saved_hint(
                            grid,
                            &font_main,
                            inv_scale,
                            initial_filter == PresetCategoryFilter::Saved
                                && saved_entries.is_empty(),
                        );
                    }
                    for &preset in LIBRARY_PRESETS {
                        spawn_preset_card(
                            grid,
                            preset,
                            &font_main,
                            inv_scale,
                            initial_filter.matches(preset),
                        );
                    }
                });

            scroll_area.spawn((
                lib_node(
                    Node {
                        position_type: PositionType::Absolute,
                        right: Val::Px(SCROLL_THUMB_RIGHT_PX),
                        top: Val::Px(GRID_PAD_Y),
                        width: Val::Px(SCROLL_THUMB_WIDTH_PX),
                        height: Val::Px(SCROLL_THUMB_HEIGHT_PX),
                        border_radius: BorderRadius::all(Val::Px(SCROLL_THUMB_RADIUS_PX)),
                        ..default()
                    },
                    inv_scale,
                ),
                BackgroundColor(SCROLL_THUMB_COLOR),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                ScrollThumb,
            ));
        });
}

fn spawn_library_browser_modal_inner(
    commands: &mut Commands,
    font_main: Handle<Font>,
    font_mono: Handle<Font>,
    overlay_cam: Entity,
    initial_filter: PresetCategoryFilter,
    #[cfg(feature = "std")] saved_entries: &[crate::audio::persistence::UserSavedPresetMeta],
    inv_scale: f32,
) {
    #[cfg(feature = "std")]
    let saved_count = if matches!(
        initial_filter,
        PresetCategoryFilter::All | PresetCategoryFilter::Saved
    ) {
        saved_entries.len()
    } else {
        0
    };
    #[cfg(not(feature = "std"))]
    let saved_count = 0usize;
    let initial_count = saved_count
        + LIBRARY_PRESETS
            .iter()
            .filter(|&&p| initial_filter.matches(p))
            .count();

    let modal = commands
        .spawn((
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
            bevy::ui::FocusPolicy::Block,
            LibraryBrowserModal,
            ActiveCategoryFilter(initial_filter),
            LibrarySearchQuery::default(),
            LibrarySearchFocus::default(),
            UiTargetCamera(overlay_cam),
            bevy::camera::visibility::RenderLayers::layer(1),
            (
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ),
            Interaction::default(),
        ))
        .id();

    let win = commands
        .spawn((
            lib_node(
                Node {
                    width: Val::Px(BROWSER_WINDOW_WIDTH),
                    height: Val::Px(DEFAULT_INITIAL_WINDOW_HEIGHT),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(BROWSER_PADDING)),
                    border: UiRect::all(Val::Px(BROWSER_BORDER_PX)),
                    border_radius: BorderRadius::all(Val::Px(BROWSER_BORDER_RADIUS)),
                    overflow: Overflow::clip_y(),
                    ..default()
                },
                inv_scale,
            ),
            BackgroundColor(BROWSER_WINDOW_BG),
            BorderColor::from(BROWSER_SUBTLE_HAIRLINE),
            LibraryBrowserWindow,
            bevy::ui::FocusPolicy::Block,
            Interaction::default(),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .id();

    commands.entity(modal).add_child(win);

    commands.entity(win).with_children(|win_builder| {
        spawn_browser_header(
            win_builder,
            &font_main,
            &font_mono,
            initial_count,
            inv_scale,
        );
        spawn_search_bar(win_builder, &font_mono, inv_scale);
        spawn_category_filters(win_builder, &font_main, initial_filter, inv_scale);
        spawn_presets_grid(
            win_builder,
            font_main,
            initial_filter,
            #[cfg(feature = "std")]
            saved_entries,
            inv_scale,
        );
    });
}

/// Spawns the warm, borderless, zoom-invariant Preset Library modal overlay on `overlay_cam`
/// if one is not already open.
pub fn spawn_library_browser_modal(
    commands: &mut Commands,
    asset_server: &AssetServer,
    overlay_cam: Entity,
) {
    spawn_library_browser_modal_with_filter(
        commands,
        asset_server,
        overlay_cam,
        PresetCategoryFilter::All,
    );
}

/// Spawns `LibraryBrowserModal` pre-selected to `initial_filter` (such as [`PresetCategoryFilter::Saved`]).
pub fn spawn_library_browser_modal_with_filter(
    commands: &mut Commands,
    asset_server: &AssetServer,
    overlay_cam: Entity,
    initial_filter: PresetCategoryFilter,
) {
    let font_main = asset_server.load(Theme::font_main());
    let font_mono = asset_server.load(Theme::font_mono());

    commands.queue(move |world: &mut World| {
        if let Some(mut filter) = world
            .query_filtered::<&mut ActiveCategoryFilter, With<LibraryBrowserModal>>()
            .iter_mut(world)
            .next()
        {
            if filter.0 != initial_filter {
                filter.0 = initial_filter;
            }
            return;
        }
        let inv_scale = inverse_hud_scale(world.get_resource::<UiScale>());
        #[cfg(feature = "std")]
        let saved_entries = world
            .get_resource::<crate::audio::persistence::UserPresetLibrary>()
            .map_or_else(Vec::new, |l| l.entries.clone());
        let mut queue = CommandQueue::default();
        let mut inner_commands = Commands::new(&mut queue, world);
        spawn_library_browser_modal_inner(
            &mut inner_commands,
            font_main,
            font_mono,
            overlay_cam,
            initial_filter,
            #[cfg(feature = "std")]
            &saved_entries,
            inv_scale,
        );
        queue.apply(world);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::library::LoadPresetEvent;

    #[test]
    fn test_presets_grid_content_height_includes_vertical_padding() {
        let rows = LIBRARY_PRESETS.len().div_ceil(GRID_COLUMNS);
        let expected = (rows as f32) * CARD_HEIGHT
            + ((rows.saturating_sub(1)) as f32) * GRID_GAP
            + 2.0 * GRID_PAD_Y;
        assert_eq!(PRESETS_GRID_CONTENT_HEIGHT, expected);
        assert_eq!(presets_grid_content_height(0), 2.0 * GRID_PAD_Y);
    }

    #[test]
    fn test_spawn_library_browser_modal_guards_duplicates_and_inverse_scales() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Font>()
            .insert_resource(UiScale(2.0));

        let overlay_cam = app.world_mut().spawn(crate::ui::editor::OverlayCamera).id();

        app.add_systems(
            Update,
            move |mut commands: Commands, asset_server: Res<AssetServer>| {
                spawn_library_browser_modal(&mut commands, &asset_server, overlay_cam);
                spawn_library_browser_modal(&mut commands, &asset_server, overlay_cam);
            },
        );

        app.update();
        app.update();

        let modal_count = app
            .world_mut()
            .query_filtered::<Entity, With<LibraryBrowserModal>>()
            .iter(app.world())
            .count();
        assert_eq!(
            modal_count, 1,
            "Repeated spawn_library_browser_modal calls must not spawn duplicate modals"
        );

        let (modal_z, focus_policy) = app
            .world_mut()
            .query_filtered::<(&GlobalZIndex, &bevy::ui::FocusPolicy), With<LibraryBrowserModal>>()
            .single(app.world())
            .expect("LibraryBrowserModal must exist");
        assert_eq!(modal_z.0, MODAL_Z_INDEX);
        assert_eq!(MODAL_Z_INDEX, 300);
        assert_eq!(*focus_policy, bevy::ui::FocusPolicy::Block);

        let win_node = app
            .world_mut()
            .query_filtered::<&Node, With<LibraryBrowserWindow>>()
            .single(app.world())
            .expect("LibraryBrowserWindow must exist");
        assert_eq!(
            win_node.width,
            Val::Px(BROWSER_WINDOW_WIDTH * 0.5),
            "Modal container width must inverse-scale by 1 / UiScale(2.0)"
        );
    }

    #[test]
    fn test_library_browser_closes_on_escape_and_backdrop_click_only() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Font>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_message::<LoadPresetEvent>()
            .add_systems(Update, handle_library_browser_interactions);

        let overlay_cam = app.world_mut().spawn(crate::ui::editor::OverlayCamera).id();
        let asset_server = app.world().resource::<AssetServer>().clone();

        {
            let mut commands = app.world_mut().commands();
            spawn_library_browser_modal(&mut commands, &asset_server, overlay_cam);
        }
        app.update();
        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<LibraryBrowserModal>>()
                .iter(app.world())
                .count(),
            1
        );

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        app.update();
        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<LibraryBrowserModal>>()
                .iter(app.world())
                .count(),
            0,
            "Pressing Escape must close LibraryBrowserModal"
        );

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();

        {
            let mut commands = app.world_mut().commands();
            spawn_library_browser_modal(&mut commands, &asset_server, overlay_cam);
        }
        app.update();

        let modal_ent = app
            .world_mut()
            .query_filtered::<Entity, With<LibraryBrowserModal>>()
            .single(app.world())
            .expect("Modal should be spawned");
        *app.world_mut()
            .get_mut::<Interaction>(modal_ent)
            .expect("Modal should have Interaction") = Interaction::Pressed;
        app.update();
        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<LibraryBrowserModal>>()
                .iter(app.world())
                .count(),
            0,
            "Clicking backdrop outside LibraryBrowserWindow must close modal"
        );
    }
}
