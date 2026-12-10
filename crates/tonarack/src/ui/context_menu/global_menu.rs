//! Global `+ Module` modal layout, header, search bar, and 3-column borderless tonal grid.

use std::{collections::HashMap, sync::OnceLock};

use bevy::prelude::*;
use vut::{Button, Interaction};

use super::{
    spawn::{
        CLOSE_BTN_BG_REST, CONTEXT_MENU_BACKDROP_Z, CONTEXT_MENU_DIALOG_Z, ContextMenuResources,
        DIALOG_HAIRLINE, DIALOG_SURFACE_BG, MIN_MENU_UI_SCALE, MODULE_CARD_BG_REST,
        extract_short_description, visible_grid_modules,
    },
    state::{
        ContextMenu, ContextMenuAction, ContextMenuBackdrop, ContextMenuDialog, ContextMenuItem,
        ModuleCategoryFilter,
    },
};
use crate::{
    core::module::ModuleRegistry,
    ui::{
        theme::Theme,
        widgets::scroll_container::{ScrollContainer, ScrollThumb},
    },
};

const MENU_FONT_SIZE_TITLE: f32 = 15.0;
const MENU_FONT_SIZE_SMALL: f32 = 11.5;
const MENU_SEARCH_HEIGHT: f32 = 38.0;
const MENU_SEARCH_FONT_SIZE: f32 = 14.0;
const HEADER_TITLE_FONT_SIZE: f32 = 21.0;
const HEADER_COUNT_FONT_SIZE: f32 = 12.0;
const CLOSE_BTN_SIZE: f32 = 32.0;

const GLOBAL_MENU_WIDTH: f32 = 820.0;
const GLOBAL_MENU_MAX_HEIGHT: f32 = 820.0;
const GLOBAL_VIEWPORT_W_RATIO: f32 = 0.92;
const MOBILE_VIEWPORT_W_RATIO: f32 = 0.94;
const GLOBAL_VIEWPORT_H_RATIO: f32 = 0.86;
const GLOBAL_DEFAULT_HEIGHT: f32 = 640.0;
const GLOBAL_DIALOG_PADDING: f32 = 22.0;
const MOBILE_DIALOG_PADDING: f32 = 14.0;
const GLOBAL_DIALOG_BORDER_PX: f32 = 1.5;
const GLOBAL_DIALOG_RADIUS: f32 = 8.0;
const MOBILE_BREAKPOINT_W_PX: f32 = 640.0;
const SINGLE_COL_BREAKPOINT_W_PX: f32 = 460.0;
const GRID_COLUMNS: usize = 3;
const TWO_GRID_COLUMNS: usize = 2;
const ONE_GRID_COLUMN: usize = 1;
const GRID_GAP: f32 = 12.0;
const GRID_PAD_X: f32 = 4.0;
const GRID_PAD_Y: f32 = 6.0;
/// Generous width slack so float rounding under any `UiScale` never wraps columns prematurely.
const GRID_ROUNDING_SLACK_PX: f32 = 14.0;
const MIN_MODULE_CARD_WIDTH: f32 = 150.0;
const MENU_CARD_HEIGHT: f32 = 104.0;
const MENU_CARD_PAD_X: f32 = 13.0;
const MENU_CARD_PAD_Y: f32 = 11.0;
const MENU_CARD_RADIUS: f32 = 6.0;
const MODULE_ICON_BADGE_PX: f32 = 28.0;
const MODULE_ICON_GLYPH_PX: f32 = 19.0;
const MODULE_ICON_BADGE_RADIUS_PX: f32 = 6.0;
const MODULE_ICON_BADGE_ALPHA: f32 = 0.14;
const MODULE_ICON_MIN_LUMA: f32 = 0.34;
const MODULE_ICON_LIFT_BLEND: f32 = 0.32;
const MODULE_HEADER_GAP_PX: f32 = 9.0;

const GLOBAL_BACKDROP_BG: Color = Color::srgba(0.06, 0.07, 0.09, 0.28);
const SEARCH_INSET_BG: Color = Color::srgb(0.88, 0.88, 0.865);
const SUBTITLE_TEXT_COLOR: Color = Theme::INK_SECONDARY;
const SCROLL_THUMB_COLOR: Color = Color::srgba(0.42, 0.47, 0.56, 0.56);
const EXPANDED_MAX_WIDTH: f32 = 1380.0;
const EXPANDED_MAX_HEIGHT: f32 = 900.0;
const EXPANDED_FONT_MULT: f32 = 1.18;
const EXPANDED_CARD_HEIGHT: f32 = 126.0;

/// Gently lifts very dark category accents (e.g. Steel Slate) so module list SVGs stay legible
/// on both Light and Dark modal card surfaces without theme-specific overrides.
#[must_use]
fn balanced_module_icon_color(accent: Color) -> Color {
    let s = accent.to_srgba();
    let luma = 0.2126 * s.red + 0.7152 * s.green + 0.0722 * s.blue;
    if luma < MODULE_ICON_MIN_LUMA {
        Color::srgb(
            s.red + (1.0 - s.red) * MODULE_ICON_LIFT_BLEND,
            s.green + (1.0 - s.green) * MODULE_ICON_LIFT_BLEND,
            s.blue + (1.0 - s.blue) * MODULE_ICON_LIFT_BLEND,
        )
    } else {
        accent
    }
}

#[derive(Debug, Clone)]
struct CachedModuleCardMeta {
    display_name: String,
    description: String,
    accent: Color,
    icon_svg_path: Option<&'static str>,
}

static MODULE_CARD_META_CACHE: OnceLock<HashMap<String, CachedModuleCardMeta>> = OnceLock::new();

fn cached_module_card_meta<'a>(
    registry: &'a ModuleRegistry,
    canonical_name: &str,
) -> Option<&'a CachedModuleCardMeta> {
    let map = MODULE_CARD_META_CACHE.get_or_init(|| {
        registry
            .modules
            .iter()
            .map(|(name, m)| {
                let display_name =
                    crate::ui::widgets::node::format_module_display_name(name).into_owned();
                let description = extract_short_description(m.documentation());
                let accent = balanced_module_icon_color(
                    crate::ui::widgets::node::module_header_accent(name),
                );
                let icon_svg_path = Some(m.icon_svg_path());
                (
                    name.clone(),
                    CachedModuleCardMeta {
                        display_name,
                        description,
                        accent,
                        icon_svg_path,
                    },
                )
            })
            .collect()
    });
    map.get(canonical_name)
}

/// Marker on each module card allowing O(N) in-place search visibility filtering (`0` entity churn).
#[derive(Component, Debug, Clone)]
pub struct GlobalMenuModuleCard {
    pub canonical_name: String,
    pub cols: usize,
    pub card_height: f32,
    pub inv_scale: f32,
}

/// Marker on the `"N modules"` subtitle inside the global module picker header.
#[derive(Component, Debug)]
pub struct GlobalMenuMatchCountText;

/// Marker on the search bar display text inside the global module picker.
#[derive(Component, Debug)]
pub struct GlobalMenuSearchInputText;

/// Marker on the inline search clear button (`Clear`) inside the global module picker.
#[derive(Component, Debug)]
pub struct GlobalMenuSearchClearButton;

/// Marker on category filter chip buttons inside the global module picker.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlobalMenuCategoryChip(pub ModuleCategoryFilter);

/// Marker on the empty-state hint displayed when zero modules match search/category filters.
#[derive(Component, Debug)]
pub struct GlobalMenuEmptyHint;

const CHIP_FONT_SIZE: f32 = 11.5;
const CHIP_PAD_X: f32 = 10.0;
const CHIP_PAD_Y: f32 = 4.5;
const CHIP_GAP: f32 = 5.0;
const CHIP_RADIUS: f32 = 5.0;
const CARD_FOCUS_BORDER_PX: f32 = 1.5;
const SEARCH_CLEAR_FONT_SIZE: f32 = 11.0;

#[must_use]
pub(super) fn format_module_count(count: usize) -> String {
    if count == 1 {
        "1 module".to_string()
    } else {
        format!("{count} modules")
    }
}

/// Computes the unscaled scrollable content height for `visible_cards` in a `cols`-column grid.
#[must_use]
pub fn compute_module_grid_content_height(
    visible_cards: usize,
    cols: usize,
    card_height: f32,
    inv_scale: f32,
) -> f32 {
    let rows = visible_cards.div_ceil(cols.max(1));
    if rows == 0 {
        0.0
    } else {
        ((rows as f32) * card_height
            + ((rows.saturating_sub(1)) as f32) * GRID_GAP
            + GRID_PAD_Y * 2.0)
            * inv_scale
    }
}

struct ModuleCardLayout {
    card_width: f32,
    card_height: f32,
    font_mult: f32,
    cols: usize,
    inv_scale: f32,
    replace_mode: bool,
    visible: bool,
    focused: bool,
}

fn spawn_module_card(
    grid: &mut ChildSpawnerCommands,
    canonical_name: &str,
    registry: &ModuleRegistry,
    font: &Handle<Font>,
    layout: &ModuleCardLayout,
) {
    let ModuleCardLayout {
        card_width,
        card_height,
        font_mult,
        cols,
        inv_scale,
        replace_mode,
        visible,
        focused,
    } = *layout;
    let fallback_meta: Option<CachedModuleCardMeta> =
        if cached_module_card_meta(registry, canonical_name).is_none() {
            registry.get(canonical_name).map(|m| CachedModuleCardMeta {
                display_name: crate::ui::widgets::node::format_module_display_name(canonical_name)
                    .into_owned(),
                description: extract_short_description(m.documentation()),
                accent: balanced_module_icon_color(crate::ui::widgets::node::module_header_accent(
                    canonical_name,
                )),
                icon_svg_path: Some(m.icon_svg_path()),
            })
        } else {
            None
        };
    let meta_ref = cached_module_card_meta(registry, canonical_name).or(fallback_meta.as_ref());
    let display_name = meta_ref.map_or(canonical_name, |m| m.display_name.as_str());
    let description = meta_ref.map_or("", |m| m.description.as_str());
    let accent = meta_ref.map_or_else(
        || {
            balanced_module_icon_color(crate::ui::widgets::node::module_header_accent(
                canonical_name,
            ))
        },
        |m| m.accent,
    );
    let icon_svg_path = meta_ref.and_then(|m| m.icon_svg_path);
    let action = if replace_mode {
        ContextMenuAction::ReplaceSelected(canonical_name.to_string())
    } else {
        ContextMenuAction::SpawnNode(canonical_name.to_string())
    };
    let icon_scale = font_mult.min(1.12);
    let border_col = if focused {
        Theme::BORDER_SELECTED
    } else {
        Color::NONE
    };
    grid.spawn((
        Button,
        Node {
            display: if visible {
                Display::Flex
            } else {
                Display::None
            },
            width: Val::Px(card_width * inv_scale),
            height: Val::Px(card_height * inv_scale),
            flex_direction: FlexDirection::Column,
            padding: UiRect::axes(
                Val::Px(MENU_CARD_PAD_X * inv_scale),
                Val::Px(MENU_CARD_PAD_Y * inv_scale),
            ),
            justify_content: JustifyContent::FlexStart,
            row_gap: Val::Px(6.0 * inv_scale),
            border: UiRect::all(Val::Px(CARD_FOCUS_BORDER_PX * inv_scale)),
            border_radius: BorderRadius::all(Val::Px(MENU_CARD_RADIUS * inv_scale)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(MODULE_CARD_BG_REST),
        BorderColor::from(border_col),
        ContextMenuItem(action),
        GlobalMenuModuleCard {
            canonical_name: canonical_name.to_string(),
            cols,
            card_height,
            inv_scale,
        },
    ))
    .with_children(|card| {
        card.spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(MODULE_HEADER_GAP_PX * inv_scale),
                flex_shrink: 0.0,
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ))
        .with_children(|header| {
            if let Some(svg_path) = icon_svg_path {
                header
                    .spawn((
                        Node {
                            width: Val::Px(MODULE_ICON_BADGE_PX * icon_scale * inv_scale),
                            height: Val::Px(MODULE_ICON_BADGE_PX * icon_scale * inv_scale),
                            border_radius: BorderRadius::all(Val::Px(
                                MODULE_ICON_BADGE_RADIUS_PX * inv_scale,
                            )),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            flex_shrink: 0.0,
                            ..default()
                        },
                        BackgroundColor(accent.with_alpha(MODULE_ICON_BADGE_ALPHA)),
                        crate::ui::theme::FixedThemeSurface,
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                    ))
                    .with_children(|badge| {
                        crate::ui::widgets::svg_path::spawn_module_svg_icon(
                            badge,
                            svg_path,
                            MODULE_ICON_GLYPH_PX * icon_scale * inv_scale,
                            accent,
                            crate::ui::widgets::svg_path::ModuleSvgIconPriority::Normal,
                        );
                    });
            }
            header.spawn((
                Text::new(display_name),
                TextFont {
                    font: bevy::text::FontSource::Handle(font.clone()),
                    font_size: bevy::text::FontSize::Px(
                        MENU_FONT_SIZE_TITLE * font_mult * inv_scale,
                    ),
                    ..default()
                },
                TextColor(Theme::INK_PRIMARY),
                Node {
                    flex_shrink: 1.0,
                    ..default()
                },
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));
        });
        card.spawn((
            Text::new(description),
            TextFont {
                font: bevy::text::FontSource::Handle(font.clone()),
                font_size: bevy::text::FontSize::Px(MENU_FONT_SIZE_SMALL * font_mult * inv_scale),
                ..default()
            },
            TextColor(SUBTITLE_TEXT_COLOR),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ));
    });
}

fn spawn_global_header(
    container: &mut ChildSpawnerCommands,
    header_title: &str,
    match_count: usize,
    (font_main, font_mono): (&Handle<Font>, &Handle<Font>),
    expanded_size: bool,
    inv_scale: f32,
) {
    container
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                margin: UiRect::bottom(Val::Px(12.0 * inv_scale)),
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ))
        .with_children(|row| {
            row.spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Baseline,
                    column_gap: Val::Px(10.0 * inv_scale),
                    ..default()
                },
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ))
            .with_children(|left| {
                left.spawn((
                    Text::new(header_title),
                    TextFont {
                        font: bevy::text::FontSource::Handle(font_main.clone()),
                        font_size: bevy::text::FontSize::Px(HEADER_TITLE_FONT_SIZE * inv_scale),
                        ..default()
                    },
                    TextColor(Theme::INK_PRIMARY),
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                ));
                left.spawn((
                    Text::new(format_module_count(match_count)),
                    TextFont {
                        font: bevy::text::FontSource::Handle(font_mono.clone()),
                        font_size: bevy::text::FontSize::Px(HEADER_COUNT_FONT_SIZE * inv_scale),
                        ..default()
                    },
                    TextColor(SUBTITLE_TEXT_COLOR),
                    GlobalMenuMatchCountText,
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                ));
            });

            row.spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0 * inv_scale),
                    ..default()
                },
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ))
            .with_children(|actions| {
                let size_icon = if expanded_size {
                    crate::ui::widgets::svg_icons::SvgIconKind::ShrinkCorners
                } else {
                    crate::ui::widgets::svg_icons::SvgIconKind::ExpandCorners
                };
                actions
                    .spawn((
                        Button,
                        Node {
                            width: Val::Px(CLOSE_BTN_SIZE * inv_scale),
                            height: Val::Px(CLOSE_BTN_SIZE * inv_scale),
                            border_radius: BorderRadius::all(Val::Px(6.0 * inv_scale)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(CLOSE_BTN_BG_REST),
                        ContextMenuItem(ContextMenuAction::ToggleModalExpand),
                    ))
                    .with_children(|btn| {
                        crate::ui::widgets::svg_icons::spawn_svg_icon(
                            btn,
                            size_icon,
                            13.0 * inv_scale,
                            Theme::INK_SECONDARY,
                        );
                    });
                actions
                    .spawn((
                        Button,
                        Node {
                            width: Val::Px(CLOSE_BTN_SIZE * inv_scale),
                            height: Val::Px(CLOSE_BTN_SIZE * inv_scale),
                            border_radius: BorderRadius::all(Val::Px(6.0 * inv_scale)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(CLOSE_BTN_BG_REST),
                        ContextMenuItem(ContextMenuAction::CloseMenu),
                    ))
                    .with_children(|btn| {
                        crate::ui::widgets::svg_icons::spawn_svg_icon(
                            btn,
                            crate::ui::widgets::svg_icons::SvgIconKind::CloseX,
                            13.0 * inv_scale,
                            Theme::INK_SECONDARY,
                        );
                    });
            });
        });
}

fn spawn_search_bar(
    container: &mut ChildSpawnerCommands,
    search_query: &str,
    font_mono: &Handle<Font>,
    font_mult: f32,
    inv_scale: f32,
) {
    container
        .spawn((
            Button,
            Node {
                width: Val::Percent(100.0),
                height: Val::Px((MENU_SEARCH_HEIGHT * font_mult.min(1.12)) * inv_scale),
                margin: UiRect::bottom(Val::Px(14.0 * inv_scale)),
                border_radius: BorderRadius::all(Val::Px(6.0 * inv_scale)),
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0 * inv_scale),
                padding: UiRect::horizontal(Val::Px(12.0 * inv_scale)),
                ..default()
            },
            BackgroundColor(SEARCH_INSET_BG),
            Interaction::default(),
            crate::ui::web_ime::GlobalMenuSearchBar,
        ))
        .with_children(|search_bar| {
            crate::ui::widgets::svg_icons::spawn_svg_icon(
                search_bar,
                crate::ui::widgets::svg_icons::SvgIconKind::SearchGlass,
                14.0 * inv_scale,
                Theme::INK_MUTED,
            );
            search_bar.spawn((
                Text::new(if search_query.is_empty() {
                    "Search modules..."
                } else {
                    search_query
                }),
                TextFont {
                    font: bevy::text::FontSource::Handle(font_mono.clone()),
                    font_size: bevy::text::FontSize::Px(
                        MENU_SEARCH_FONT_SIZE * font_mult.min(1.12) * inv_scale,
                    ),
                    ..default()
                },
                TextColor(if search_query.is_empty() {
                    Theme::INK_MUTED
                } else {
                    Theme::INK_PRIMARY
                }),
                GlobalMenuSearchInputText,
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));
            search_bar
                .spawn((
                    Button,
                    Node {
                        display: if search_query.is_empty() {
                            Display::None
                        } else {
                            Display::Flex
                        },
                        margin: UiRect::left(Val::Auto),
                        padding: UiRect::axes(Val::Px(7.0 * inv_scale), Val::Px(2.0 * inv_scale)),
                        min_height: Val::Px(20.0 * inv_scale),
                        flex_shrink: 0.0,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border_radius: BorderRadius::all(Val::Px(4.0 * inv_scale)),
                        ..default()
                    },
                    BackgroundColor(Theme::CHASSIS_KEYCAP),
                    GlobalMenuSearchClearButton,
                    ContextMenuItem(ContextMenuAction::ClearSearch),
                    Interaction::default(),
                ))
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("Clear"),
                        TextFont {
                            font: bevy::text::FontSource::Handle(font_mono.clone()),
                            font_size: bevy::text::FontSize::Px(SEARCH_CLEAR_FONT_SIZE * inv_scale),
                            ..default()
                        },
                        TextColor(Theme::INK_PRIMARY),
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                    ));
                });
        });
}

fn spawn_category_filter_row(
    container: &mut ChildSpawnerCommands,
    font_main: &Handle<Font>,
    active_category: ModuleCategoryFilter,
    inv_scale: f32,
) {
    container
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                column_gap: Val::Px(CHIP_GAP * inv_scale),
                row_gap: Val::Px(CHIP_GAP * inv_scale),
                margin: UiRect::bottom(Val::Px(10.0 * inv_scale)),
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ))
        .with_children(|row| {
            for cat in ModuleCategoryFilter::ALL {
                let is_active = cat == active_category;
                let bg = if is_active {
                    Theme::CHASSIS_KEYCAP_ACTIVE
                } else {
                    Color::NONE
                };
                let fg = if is_active {
                    Color::WHITE
                } else {
                    Theme::INK_SECONDARY
                };
                row.spawn((
                    Button,
                    Node {
                        padding: UiRect::axes(
                            Val::Px(CHIP_PAD_X * inv_scale),
                            Val::Px(CHIP_PAD_Y * inv_scale),
                        ),
                        border_radius: BorderRadius::all(Val::Px(CHIP_RADIUS * inv_scale)),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    BackgroundColor(bg),
                    BorderColor::from(Color::NONE),
                    crate::ui::theme::FixedThemeSurface,
                    GlobalMenuCategoryChip(cat),
                    ContextMenuItem(ContextMenuAction::SetCategoryFilter(cat)),
                    Interaction::default(),
                ))
                .with_children(|chip| {
                    chip.spawn((
                        Text::new(cat.label()),
                        TextFont {
                            font: bevy::text::FontSource::Handle(font_main.clone()),
                            font_size: bevy::text::FontSize::Px(CHIP_FONT_SIZE * inv_scale),
                            ..default()
                        },
                        TextLayout::no_wrap(),
                        TextColor(fg),
                        crate::ui::theme::FixedThemeSurface,
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                    ));
                });
            }
        });
}

pub(super) fn spawn_global_menu(
    commands: &mut Commands,
    search_query: &str,
    resources: &ContextMenuResources,
    overlay_cam: Entity,
    window_size: Option<(f32, f32)>,
    (replace_count, expanded_size): (Option<usize>, bool),
) {
    let font_main = resources.font;
    let font_mono = resources.asset_server.load(Theme::font_mono());
    let inv_scale = 1.0 / resources.ui_scale.max(MIN_MENU_UI_SCALE);
    let filtered =
        visible_grid_modules(resources.registry, search_query, resources.category_filter);
    let spawn_all =
        search_query.is_empty() && resources.category_filter == ModuleCategoryFilter::All;
    let items_to_spawn = if spawn_all {
        visible_grid_modules(resources.registry, "", ModuleCategoryFilter::All)
    } else {
        filtered.clone()
    };
    let matched_set: std::collections::HashSet<&str> = filtered.iter().copied().collect();
    let focused_name = filtered
        .get(
            resources
                .selected_index
                .min(filtered.len().saturating_sub(1)),
        )
        .copied();
    let font_mult = if expanded_size {
        EXPANDED_FONT_MULT
    } else {
        1.0
    };
    let card_height = if expanded_size {
        EXPANDED_CARD_HEIGHT
    } else {
        MENU_CARD_HEIGHT
    };

    let (dialog_w, dialog_h, dialog_pad, cols) = window_size.map_or(
        (
            if expanded_size {
                1120.0
            } else {
                GLOBAL_MENU_WIDTH
            },
            if expanded_size {
                780.0
            } else {
                GLOBAL_DEFAULT_HEIGHT
            },
            GLOBAL_DIALOG_PADDING,
            GRID_COLUMNS,
        ),
        |(w, h)| {
            let is_mobile = w < MOBILE_BREAKPOINT_W_PX;
            let w_ratio = if expanded_size || is_mobile {
                MOBILE_VIEWPORT_W_RATIO
            } else {
                GLOBAL_VIEWPORT_W_RATIO
            };
            let h_ratio = if expanded_size {
                0.92
            } else {
                GLOBAL_VIEWPORT_H_RATIO
            };
            let max_w = if expanded_size {
                EXPANDED_MAX_WIDTH
            } else {
                GLOBAL_MENU_WIDTH
            };
            let max_h = if expanded_size {
                EXPANDED_MAX_HEIGHT
            } else {
                GLOBAL_MENU_MAX_HEIGHT
            };
            let pad = if is_mobile {
                MOBILE_DIALOG_PADDING
            } else {
                GLOBAL_DIALOG_PADDING
            };
            let grid_cols = if w < SINGLE_COL_BREAKPOINT_W_PX {
                ONE_GRID_COLUMN
            } else if is_mobile {
                TWO_GRID_COLUMNS
            } else {
                GRID_COLUMNS
            };
            (
                max_w.min(w * w_ratio),
                (h * h_ratio).min(max_h),
                pad,
                grid_cols,
            )
        },
    );
    let available_grid_w = dialog_w
        - dialog_pad * 2.0
        - GRID_PAD_X * 2.0
        - GRID_GAP * ((cols - 1) as f32)
        - GRID_ROUNDING_SLACK_PX;
    let card_width = (available_grid_w / cols as f32)
        .floor()
        .max(MIN_MODULE_CARD_WIDTH);

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            Interaction::default(),
            bevy::ui::FocusPolicy::Block,
            ContextMenuBackdrop,
            ContextMenu,
            BackgroundColor(GLOBAL_BACKDROP_BG),
            GlobalZIndex(CONTEXT_MENU_BACKDROP_Z),
            UiTargetCamera(overlay_cam),
            bevy::camera::visibility::RenderLayers::layer(1),
        ))
        .with_children(|parent| {
            parent
                .spawn((
                    Node {
                        width: Val::Px(dialog_w * inv_scale),
                        height: Val::Px(dialog_h * inv_scale),
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::all(Val::Px(dialog_pad * inv_scale)),
                        border: UiRect::all(Val::Px(GLOBAL_DIALOG_BORDER_PX * inv_scale)),
                        border_radius: BorderRadius::all(Val::Px(GLOBAL_DIALOG_RADIUS * inv_scale)),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    Interaction::default(),
                    bevy::ui::FocusPolicy::Block,
                    ContextMenuDialog,
                    GlobalZIndex(CONTEXT_MENU_DIALOG_Z),
                    BackgroundColor(DIALOG_SURFACE_BG),
                    BorderColor::from(DIALOG_HAIRLINE),
                ))
                .with_children(|container| {
                    let title = match replace_count {
                        Some(1) => "Replace Module".to_string(),
                        Some(n) => format!("Replace {n} Modules"),
                        None => "Add Module".to_string(),
                    };
                    spawn_global_header(
                        container,
                        &title,
                        filtered.len(),
                        (font_main, &font_mono),
                        expanded_size,
                        inv_scale,
                    );
                    spawn_search_bar(container, search_query, &font_mono, font_mult, inv_scale);
                    spawn_category_filter_row(
                        container,
                        font_main,
                        resources.category_filter,
                        inv_scale,
                    );
                    spawn_scrollable_module_grid(
                        container,
                        &items_to_spawn,
                        &matched_set,
                        focused_name,
                        resources,
                        font_main,
                        &ModuleGridSpawnSpec {
                            card_width,
                            card_height,
                            font_mult,
                            cols,
                            replace_mode: replace_count.is_some(),
                            inv_scale,
                        },
                    );
                });
        });
}

struct ModuleGridSpawnSpec {
    card_width: f32,
    card_height: f32,
    font_mult: f32,
    cols: usize,
    replace_mode: bool,
    inv_scale: f32,
}

fn spawn_scrollable_module_grid(
    container: &mut ChildSpawnerCommands,
    all_items: &[&str],
    matched_set: &std::collections::HashSet<&str>,
    focused_name: Option<&str>,
    resources: &ContextMenuResources,
    font: &Handle<Font>,
    spec: &ModuleGridSpawnSpec,
) {
    let inv_scale = spec.inv_scale;
    let content_h_unscaled = compute_module_grid_content_height(
        matched_set.len(),
        spec.cols,
        spec.card_height,
        inv_scale,
    );

    container
        .spawn((
            Node {
                width: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                flex_basis: Val::Px(0.0),
                flex_grow: 1.0,
                flex_shrink: 1.0,
                overflow: Overflow::clip_y(),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            BackgroundColor(Color::NONE),
            ScrollContainer {
                content_height: Some(content_h_unscaled),
                ..default()
            },
            Interaction::default(),
            bevy::ui::RelativeCursorPosition::default(),
        ))
        .with_children(|scroll_viewport| {
            scroll_viewport
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(0.0),
                        display: Display::Flex,
                        flex_wrap: FlexWrap::Wrap,
                        width: Val::Percent(100.0),
                        padding: UiRect::axes(
                            Val::Px(GRID_PAD_X * inv_scale),
                            Val::Px(GRID_PAD_Y * inv_scale),
                        ),
                        row_gap: Val::Px(GRID_GAP * inv_scale),
                        column_gap: Val::Px(GRID_GAP * inv_scale),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                ))
                .with_children(|grid| {
                    grid.spawn((
                        Node {
                            display: if matched_set.is_empty() {
                                Display::Flex
                            } else {
                                Display::None
                            },
                            width: Val::Percent(100.0),
                            padding: UiRect::vertical(Val::Px(42.0 * inv_scale)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        GlobalMenuEmptyHint,
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                    ))
                    .with_children(|empty| {
                        empty.spawn((
                            Text::new("No matching modules"),
                            TextFont {
                                font: bevy::text::FontSource::Handle(font.clone()),
                                font_size: bevy::text::FontSize::Px(14.0 * inv_scale),
                                ..default()
                            },
                            TextColor(Theme::INK_MUTED),
                            Pickable::IGNORE,
                            bevy::ui::FocusPolicy::Pass,
                        ));
                    });
                    for &item in all_items {
                        let visible = matched_set.contains(item);
                        let focused = visible && focused_name == Some(item);
                        spawn_module_card(
                            grid,
                            item,
                            resources.registry,
                            font,
                            &ModuleCardLayout {
                                card_width: spec.card_width,
                                card_height: spec.card_height,
                                font_mult: spec.font_mult,
                                cols: spec.cols,
                                inv_scale,
                                replace_mode: spec.replace_mode,
                                visible,
                                focused,
                            },
                        );
                    }
                });

            scroll_viewport.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    right: Val::Px(inv_scale),
                    top: Val::Px(GRID_PAD_Y * inv_scale),
                    width: Val::Px(5.5 * inv_scale),
                    height: Val::Px(48.0 * inv_scale),
                    border_radius: BorderRadius::all(Val::Px(3.0 * inv_scale)),
                    ..default()
                },
                BackgroundColor(SCROLL_THUMB_COLOR),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                ScrollThumb,
            ));
        });
}
