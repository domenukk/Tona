use bevy::{
    ecs::system::SystemParam,
    input::{ButtonState, keyboard::Key},
    prelude::*,
};
use vut::{Button, Interaction};

use super::{
    global_menu::{
        GlobalMenuCategoryChip, GlobalMenuEmptyHint, GlobalMenuMatchCountText,
        GlobalMenuModuleCard, GlobalMenuSearchClearButton, GlobalMenuSearchInputText,
        format_module_count,
    },
    spawn::{
        ACTION_BTN_BG_HOVER, ACTION_BTN_BG_REST, CLOSE_BTN_BG_HOVER, CLOSE_BTN_BG_REST,
        ContextMenuResources, DESTRUCTIVE_BTN_BG_HOVER, DESTRUCTIVE_BTN_BG_REST,
        MODULE_CARD_BG_HOVER, MODULE_CARD_BG_REST, best_match_index_in_grid, spawn_context_menu,
        visible_grid_modules,
    },
    state::{
        ContextMenu, ContextMenuAction, ContextMenuBackdrop, ContextMenuDialog, ContextMenuItem,
        ContextMenuState, MenuContext, ModuleCategoryFilter,
    },
};
use crate::{
    core::module::ModuleRegistry,
    ui::{library::commands_despawn_recursive, theme::Theme, undo::UndoCommand as _},
};

const DUPLICATE_NODE_OFFSET: Vec2 = Vec2::new(36.0, 36.0);
const DEFAULT_GRID_COLS: usize = 3;

type ContextMenuInputQueries<'w, 's> = (
    Query<'w, 's, &'static Interaction, (With<ContextMenuBackdrop>, Changed<Interaction>)>,
    Query<'w, 's, &'static Interaction, With<ContextMenuDialog>>,
    Query<'w, 's, &'static Interaction, With<ContextMenuItem>>,
    Query<'w, 's, &'static GlobalMenuModuleCard>,
);

type ContextMenuKeyResources<'w, 's> = (
    Res<'w, ButtonInput<KeyCode>>,
    Option<MessageReader<'w, 's, bevy::input::keyboard::KeyboardInput>>,
    Option<ResMut<'w, crate::ui::keybindings::EscapeKeyLatch>>,
);

/// Handles `Escape` (across all `MenuContext` variants), backdrop clicks, live search typing,
/// arrow-key grid navigation, and `Enter` to spawn the highlighted filtered module match.
pub fn handle_context_menu_input(
    mut state: ResMut<ContextMenuState>,
    (backdrop_query, dialog_query, item_query, cards_query): ContextMenuInputQueries,
    registry: Option<Res<ModuleRegistry>>,
    (keyboard_input, mut char_input_events, mut escape_latch): ContextMenuKeyResources,
) {
    if !state.is_open {
        if state.submit_first_match {
            state.submit_first_match = false;
        }
        if state.selected_index != 0 {
            state.selected_index = 0;
        }
        if state.category_filter != ModuleCategoryFilter::All {
            state.category_filter = ModuleCategoryFilter::All;
        }
        if let Some(ref mut events) = char_input_events {
            events.clear();
        }
        return;
    }

    if keyboard_input.just_pressed(KeyCode::Escape) {
        state.is_open = false;
        state.submit_first_match = false;
        if let Some(ref mut latch) = escape_latch {
            latch.consume();
        }
        if let Some(ref mut events) = char_input_events {
            events.clear();
        }
        return;
    }

    let inside_dialog_or_item = dialog_query
        .iter()
        .chain(item_query.iter())
        .any(|i| matches!(*i, Interaction::Pressed | Interaction::Hovered));

    if !inside_dialog_or_item {
        for interaction in &backdrop_query {
            if *interaction == Interaction::Pressed {
                state.is_open = false;
                state.submit_first_match = false;
            }
        }
    }

    let modifier_held = keyboard_input.any_pressed([
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
        KeyCode::AltLeft,
        KeyCode::AltRight,
    ]);

    let is_picker = matches!(
        state.context,
        MenuContext::Global | MenuContext::ReplaceSelected { .. }
    );
    let mut query_edited = false;
    let mut enter_handled = false;
    if let Some(ref mut events) = char_input_events {
        for event in events.read() {
            if event.state != ButtonState::Pressed {
                continue;
            }
            if event.key_code == KeyCode::Escape || matches!(event.logical_key, Key::Escape) {
                state.is_open = false;
                state.submit_first_match = false;
                if let Some(ref mut latch) = escape_latch {
                    latch.consume();
                }
                continue;
            }
            if !is_picker {
                continue;
            }
            if event.key_code == KeyCode::Enter || matches!(event.logical_key, Key::Enter) {
                state.submit_first_match = true;
                enter_handled = true;
                continue;
            }
            if event.key_code == KeyCode::Backspace {
                if state.search_query.pop().is_some() {
                    query_edited = true;
                }
                continue;
            }
            if !modifier_held
                && let Some(text) = vut::widgets::text_input::extract_keyboard_input_text(event)
            {
                for c in text.chars() {
                    if !c.is_control() {
                        state.search_query.push(c);
                        query_edited = true;
                    }
                }
            }
        }
    }

    if is_picker && query_edited {
        state.selected_index = registry.as_deref().map_or(0, |reg| {
            let visible = visible_grid_modules(reg, &state.search_query, state.category_filter);
            best_match_index_in_grid(&visible, &state.search_query)
        });
    }

    if state.is_open && is_picker && !modifier_held {
        let cols = cards_query
            .iter()
            .next()
            .map_or(DEFAULT_GRID_COLS, |c| c.cols.max(1));
        let visible_len = registry.as_deref().map_or(0, |reg| {
            visible_grid_modules(reg, &state.search_query, state.category_filter).len()
        });
        if visible_len > 0 {
            let cur = state.selected_index.min(visible_len - 1);
            let next = if keyboard_input.just_pressed(KeyCode::ArrowRight) {
                Some((cur + 1).min(visible_len - 1))
            } else if keyboard_input.just_pressed(KeyCode::ArrowLeft) {
                Some(cur.saturating_sub(1))
            } else if keyboard_input.just_pressed(KeyCode::ArrowDown) {
                Some((cur + cols).min(visible_len - 1))
            } else if keyboard_input.just_pressed(KeyCode::ArrowUp) {
                Some(cur.saturating_sub(cols))
            } else {
                None
            };
            if let Some(idx) = next {
                state.selected_index = idx;
            }
        } else if state.selected_index != 0 {
            state.selected_index = 0;
        }
    }

    if !enter_handled && state.is_open && is_picker && keyboard_input.just_pressed(KeyCode::Enter) {
        state.submit_first_match = true;
    }
}

type ContextMenuHoverQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        &'static ContextMenuItem,
        &'static mut BackgroundColor,
    ),
    (Changed<Interaction>, With<Button>),
>;

/// Applies theme-aware tactile hover and press states to module cards, action items, and close buttons.
pub fn update_context_menu_hover_visuals(
    theme_mode: Option<Res<crate::ui::theme::WorkspaceThemeMode>>,
    mut q_items: ContextMenuHoverQuery,
) {
    let mode = crate::ui::theme::WorkspaceThemeMode::resolve(theme_mode.as_deref());
    let palette = mode.palette();
    let (card_rest, card_hover) = if mode.is_dark() {
        (palette.card_surface_bg, palette.card_hover_bg)
    } else {
        (MODULE_CARD_BG_REST, MODULE_CARD_BG_HOVER)
    };
    let (act_rest, act_hover, close_hover) = if mode.is_dark() {
        (
            palette.chassis_keycap,
            palette.chassis_keycap_hover,
            palette.chassis_keycap_hover,
        )
    } else {
        (ACTION_BTN_BG_REST, ACTION_BTN_BG_HOVER, CLOSE_BTN_BG_HOVER)
    };
    for (interaction, item, mut bg) in &mut q_items {
        let hovered = matches!(*interaction, Interaction::Hovered | Interaction::Pressed);
        let target = match item.0 {
            ContextMenuAction::SpawnNode(_) | ContextMenuAction::ReplaceSelected(_) => {
                if hovered {
                    card_hover
                } else {
                    card_rest
                }
            }
            ContextMenuAction::DeleteNode(..) | ContextMenuAction::DeleteWire(_) => {
                if hovered {
                    DESTRUCTIVE_BTN_BG_HOVER
                } else {
                    DESTRUCTIVE_BTN_BG_REST
                }
            }
            ContextMenuAction::DisconnectPort(..)
            | ContextMenuAction::MidiLearn(..)
            | ContextMenuAction::OpenReplaceForNode(_)
            | ContextMenuAction::DuplicateNode(_)
            | ContextMenuAction::ToggleBypassNode(..)
            | ContextMenuAction::ToggleCollapseNode(..)
            | ContextMenuAction::OpenModuleDocs { .. }
            | ContextMenuAction::ClearSearch => {
                if hovered {
                    act_hover
                } else {
                    act_rest
                }
            }
            ContextMenuAction::SetCategoryFilter(_) => continue,
            ContextMenuAction::CloseMenu | ContextMenuAction::ToggleModalExpand => {
                if hovered {
                    close_hover
                } else {
                    CLOSE_BTN_BG_REST
                }
            }
        };
        if bg.0 != target {
            bg.0 = target;
        }
    }
}

#[derive(Default, Debug)]
pub struct GlobalMenuFilterSnapshot {
    spawned_all_cards: bool,
    last_context: Option<MenuContext>,
    last_expanded: bool,
    last_scale_bits: u32,
    last_query: String,
    last_category: ModuleCategoryFilter,
    last_selected_index: usize,
    last_dark: Option<bool>,
}

type GlobalMenuCountFilter = (
    With<GlobalMenuMatchCountText>,
    Without<GlobalMenuSearchInputText>,
);

type GlobalMenuSearchFilter = (
    With<GlobalMenuSearchInputText>,
    Without<GlobalMenuMatchCountText>,
);

type GlobalMenuSearchQuery<'w, 's> =
    Query<'w, 's, (&'static mut Text, &'static mut TextColor), GlobalMenuSearchFilter>;

type GlobalMenuCardQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        &'static mut BorderColor,
        &'static GlobalMenuModuleCard,
    ),
    (
        Without<GlobalMenuSearchClearButton>,
        Without<GlobalMenuEmptyHint>,
        Without<GlobalMenuCategoryChip>,
    ),
>;

type GlobalMenuChipQuery<'w, 's> = Query<
    'w,
    's,
    (
        Ref<'static, Interaction>,
        &'static GlobalMenuCategoryChip,
        &'static mut BackgroundColor,
        &'static Children,
    ),
    Without<GlobalMenuModuleCard>,
>;

type NodeFlagsQuery<'w, 's> = Query<
    'w,
    's,
    (
        Has<crate::ui::widgets::blocks_lens::NodeBypassed>,
        Has<crate::ui::widgets::node::NodeCollapsed>,
    ),
>;

type ClearSearchBtnNodeQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Node,
    (
        With<GlobalMenuSearchClearButton>,
        Without<GlobalMenuModuleCard>,
        Without<GlobalMenuEmptyHint>,
    ),
>;

type EmptyHintNodeQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Node,
    (
        With<GlobalMenuEmptyHint>,
        Without<GlobalMenuModuleCard>,
        Without<GlobalMenuSearchClearButton>,
    ),
>;

#[derive(SystemParam)]
pub struct GlobalMenuInPlaceFilterQueries<'w, 's> {
    window_query: Query<'w, 's, &'static Window>,
    overlay_camera: Query<'w, 's, Entity, With<crate::ui::editor::OverlayCamera>>,
    cards: GlobalMenuCardQuery<'w, 's>,
    chips: GlobalMenuChipQuery<'w, 's>,
    chip_text_colors: Query<'w, 's, &'static mut TextColor, Without<GlobalMenuSearchInputText>>,
    clear_btn: ClearSearchBtnNodeQuery<'w, 's>,
    empty_hint: EmptyHintNodeQuery<'w, 's>,
    count_txt: Query<'w, 's, &'static mut Text, GlobalMenuCountFilter>,
    search_txt: GlobalMenuSearchQuery<'w, 's>,
    scroll_q: Query<'w, 's, &'static mut crate::ui::widgets::scroll_container::ScrollContainer>,
    node_flags_q: NodeFlagsQuery<'w, 's>,
    snap: Local<'s, GlobalMenuFilterSnapshot>,
}

impl std::fmt::Debug for GlobalMenuInPlaceFilterQueries<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlobalMenuInPlaceFilterQueries")
            .finish_non_exhaustive()
    }
}

type UpdateContextMenuResources<'w> = (
    Res<'w, ModuleRegistry>,
    Res<'w, AssetServer>,
    Option<Res<'w, UiScale>>,
    Option<Res<'w, crate::ui::theme::WorkspaceThemeMode>>,
);

struct GridCardMetrics {
    cols: usize,
    card_height: f32,
    inv_scale: f32,
}

fn sync_category_chip_styles(
    active: ModuleCategoryFilter,
    palette: &crate::ui::theme::ThemePalette,
    chips: &mut GlobalMenuChipQuery,
    text_colors: &mut Query<&mut TextColor, Without<GlobalMenuSearchInputText>>,
) {
    for (inter, chip, mut bg, children) in chips.iter_mut() {
        let is_active = chip.0 == active;
        let is_hovered = matches!(*inter, Interaction::Hovered | Interaction::Pressed);
        let want_bg = if is_active {
            palette.chassis_keycap_active
        } else if is_hovered {
            palette.chassis_keycap_hover
        } else {
            Color::NONE
        };
        if bg.0 != want_bg {
            bg.0 = want_bg;
        }
        let want_fg = if is_active {
            palette.chassis_keycap_active_text
        } else if is_hovered {
            palette.ink_primary
        } else {
            palette.ink_secondary
        };
        for child in children.iter() {
            if let Ok(mut tc) = text_colors.get_mut(child)
                && tc.0 != want_fg
            {
                tc.0 = want_fg;
            }
        }
    }
}

pub fn update_context_menu_ui(
    mut commands: Commands,
    state: Res<ContextMenuState>,
    menu_query: Query<Entity, With<ContextMenu>>,
    children_query: Query<&Children>,
    (registry, asset_server, ui_scale, theme_mode): UpdateContextMenuResources,
    mut filter_q: GlobalMenuInPlaceFilterQueries,
) {
    let Some(overlay_cam) = filter_q.overlay_camera.iter().next() else {
        return;
    };

    if !state.is_open {
        for entity in &menu_query {
            commands_despawn_recursive(entity, &mut commands, &children_query);
        }
        filter_q.snap.spawned_all_cards = false;
        filter_q.snap.last_context = None;
        filter_q.snap.last_dark = None;
        return;
    }

    let mode = crate::ui::theme::WorkspaceThemeMode::resolve(theme_mode.as_deref());
    let theme_palette = mode.palette();
    let scale = ui_scale.as_ref().map_or(1.0, |s| s.0);
    let ui_scale_changed = ui_scale.as_ref().is_some_and(DetectChanges::is_changed)
        || scale.to_bits() != filter_q.snap.last_scale_bits;
    let is_searchable_modal = matches!(
        state.context,
        MenuContext::Global | MenuContext::ReplaceSelected { .. }
    );
    let can_filter_in_place = !menu_query.is_empty()
        && is_searchable_modal
        && filter_q.snap.spawned_all_cards
        && !ui_scale_changed
        && filter_q.snap.last_expanded == state.expanded_size
        && filter_q.snap.last_context.as_ref() == Some(&state.context)
        && !filter_q.cards.is_empty();

    if can_filter_in_place {
        let query_or_cat_changed = filter_q.snap.last_query != state.search_query
            || filter_q.snap.last_category != state.category_filter;
        let sel_changed = filter_q.snap.last_selected_index != state.selected_index;
        let theme_changed = filter_q.snap.last_dark != Some(mode.is_dark());
        let chip_hover_changed = filter_q.chips.iter().any(|(i, ..)| i.is_changed());

        if query_or_cat_changed || theme_changed || chip_hover_changed {
            sync_category_chip_styles(
                state.category_filter,
                &theme_palette,
                &mut filter_q.chips,
                &mut filter_q.chip_text_colors,
            );
        }

        if query_or_cat_changed || sel_changed || theme_changed {
            let visible =
                visible_grid_modules(&registry, &state.search_query, state.category_filter);
            let matched: std::collections::HashSet<&str> = visible.iter().copied().collect();
            let focused_name = visible
                .get(state.selected_index.min(visible.len().saturating_sub(1)))
                .copied();
            let mut metrics = GridCardMetrics {
                cols: DEFAULT_GRID_COLS,
                card_height: 104.0,
                inv_scale: 1.0,
            };
            let focus_border = BorderColor::from(theme_palette.selected_border);
            let none_border = BorderColor::from(Color::NONE);
            for (mut node, mut border, card) in &mut filter_q.cards {
                metrics = GridCardMetrics {
                    cols: card.cols,
                    card_height: card.card_height,
                    inv_scale: card.inv_scale,
                };
                let is_vis = matched.contains(card.canonical_name.as_str());
                let target_disp = if is_vis { Display::Flex } else { Display::None };
                if node.display != target_disp {
                    node.display = target_disp;
                }
                let want_border = if is_vis && focused_name == Some(card.canonical_name.as_str()) {
                    focus_border
                } else {
                    none_border
                };
                if *border != want_border {
                    *border = want_border;
                }
            }
            if query_or_cat_changed {
                let count_str = format_module_count(visible.len());
                for mut txt in &mut filter_q.count_txt {
                    if txt.0 != count_str {
                        txt.0.clone_from(&count_str);
                    }
                }
                let clear_disp = if state.search_query.is_empty() {
                    Display::None
                } else {
                    Display::Flex
                };
                for mut clear_node in &mut filter_q.clear_btn {
                    if clear_node.display != clear_disp {
                        clear_node.display = clear_disp;
                    }
                }
                let empty_disp = if visible.is_empty() {
                    Display::Flex
                } else {
                    Display::None
                };
                for mut empty_node in &mut filter_q.empty_hint {
                    if empty_node.display != empty_disp {
                        empty_node.display = empty_disp;
                    }
                }
                let new_content_h = super::global_menu::compute_module_grid_content_height(
                    visible.len(),
                    metrics.cols,
                    metrics.card_height,
                    metrics.inv_scale,
                );
                for mut sc in &mut filter_q.scroll_q {
                    sc.content_height = Some(new_content_h);
                    sc.scroll_offset = 0.0;
                }
            }
            if query_or_cat_changed || theme_changed {
                let (search_str, search_col) = if state.search_query.is_empty() {
                    ("Search modules...", theme_palette.ink_muted)
                } else {
                    (state.search_query.as_str(), theme_palette.ink_primary)
                };
                for (mut txt, mut col) in &mut filter_q.search_txt {
                    if txt.0 != search_str {
                        txt.0 = search_str.to_string();
                    }
                    if col.0 != search_col {
                        col.0 = search_col;
                    }
                }
            }
            filter_q.snap.last_query.clone_from(&state.search_query);
            filter_q.snap.last_category = state.category_filter;
            filter_q.snap.last_selected_index = state.selected_index;
            filter_q.snap.last_dark = Some(mode.is_dark());
        }
        return;
    }

    if menu_query.is_empty() || state.is_changed() || ui_scale_changed {
        for entity in &menu_query {
            commands_despawn_recursive(entity, &mut commands, &children_query);
        }

        let (node_is_bypassed, node_is_collapsed) = match state.context {
            MenuContext::Node { entity, .. } => {
                filter_q.node_flags_q.get(entity).unwrap_or((false, false))
            }
            _ => (false, false),
        };
        let font = asset_server.load(Theme::font_main());
        let position = state.position;

        spawn_context_menu(
            &mut commands,
            position,
            &state.context,
            &state.search_query,
            ContextMenuResources {
                registry: &registry,
                font: &font,
                asset_server: &asset_server,
                ui_scale: scale,
                expanded_size: state.expanded_size,
                category_filter: state.category_filter,
                selected_index: state.selected_index,
                node_is_bypassed,
                node_is_collapsed,
            },
            overlay_cam,
            &filter_q.window_query,
        );
        filter_q.snap.spawned_all_cards = is_searchable_modal
            && state.search_query.is_empty()
            && state.category_filter == ModuleCategoryFilter::All;
        filter_q.snap.last_context = Some(state.context.clone());
        filter_q.snap.last_expanded = state.expanded_size;
        filter_q.snap.last_scale_bits = scale.to_bits();
        filter_q.snap.last_query.clone_from(&state.search_query);
        filter_q.snap.last_category = state.category_filter;
        filter_q.snap.last_selected_index = state.selected_index;
        filter_q.snap.last_dark = None;
    }
}

type MenuItemQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static ContextMenuItem),
    (Changed<Interaction>, With<Button>),
>;

#[derive(SystemParam, Debug)]
pub struct ContextMenuInteractionParams<'w, 's> {
    interaction_query: MenuItemQuery<'w, 's>,
    state: ResMut<'w, ContextMenuState>,
    tonarack_state: ResMut<'w, crate::core::state::TonaRackState>,
    registry: Res<'w, ModuleRegistry>,
    world_query: Query<'w, 's, Entity, With<crate::ui::editor::GraphEditorWorld>>,
    asset_server: Res<'w, AssetServer>,
    audio_graph: ResMut<'w, crate::audio::graph::AudioGraph>,
    undo_stack: Option<ResMut<'w, crate::ui::undo::UndoStack>>,
    children_query: Query<'w, 's, &'static Children>,
    cable_query: Query<'w, 's, &'static crate::ui::widgets::cables_3d::Cable3d>,
    touches: Option<Res<'w, Touches>>,
    scroll_q: Query<'w, 's, &'static crate::ui::widgets::scroll_container::ScrollContainer>,
    pending_touch_action: Local<'s, Option<ContextMenuAction>>,
}

pub fn handle_context_menu_interactions(
    mut commands: Commands,
    mut params: ContextMenuInteractionParams,
) {
    let use_undo = params.undo_stack.is_some();

    if params.state.is_open && params.state.submit_first_match {
        params.state.submit_first_match = false;
        let visible = visible_grid_modules(
            &params.registry,
            &params.state.search_query,
            params.state.category_filter,
        );
        let chosen = visible
            .get(
                params
                    .state
                    .selected_index
                    .min(visible.len().saturating_sub(1)),
            )
            .map(|name| (*name).to_string());
        if let Some(module_name) = chosen {
            if matches!(params.state.context, MenuContext::ReplaceSelected { .. }) {
                commands.queue(move |world: &mut World| {
                    crate::ui::selection_tools::execute_replace_selected_nodes(world, module_name);
                });
            } else {
                handle_spawn_node(&mut commands, &mut params, use_undo, &module_name);
            }
            params.state.is_open = false;
            return;
        }
    }

    // Touch scroll guard: arm module card taps on touch-down and execute strictly on finger
    // release when the vertical scroll container has not been swiped past `SCROLL_TAP_SLOP_PX`.
    let touch_down = params
        .touches
        .as_deref()
        .is_some_and(|t| t.iter().next().is_some());
    let touch_released = params
        .touches
        .as_deref()
        .is_some_and(Touches::any_just_released);
    let scrolled_far = params
        .scroll_q
        .iter()
        .any(crate::ui::widgets::scroll_container::ScrollContainer::exceeded_tap_slop);
    if scrolled_far {
        *params.pending_touch_action = None;
    }

    let mut pressed_actions: Vec<ContextMenuAction> = Vec::new();
    if touch_released && !scrolled_far {
        if let Some(act) = params.pending_touch_action.take() {
            pressed_actions.push(act);
        }
    } else if !touch_down {
        *params.pending_touch_action = None;
    }

    if !params.interaction_query.is_empty() {
        for (interaction, item) in &params.interaction_query {
            if *interaction != Interaction::Pressed {
                continue;
            }
            let is_scrollable_card = matches!(
                item.0,
                ContextMenuAction::SpawnNode(_) | ContextMenuAction::ReplaceSelected(_)
            );
            if is_scrollable_card && touch_down {
                if !scrolled_far {
                    *params.pending_touch_action = Some(item.0.clone());
                }
            } else if !(is_scrollable_card && scrolled_far) {
                pressed_actions.push(item.0.clone());
            }
        }
    }

    if pressed_actions.is_empty() {
        return;
    }

    for action in &pressed_actions {
        if !params.state.is_open {
            break;
        }
        match action {
            ContextMenuAction::SpawnNode(module_name) => {
                handle_spawn_node(&mut commands, &mut params, use_undo, module_name);
            }
            ContextMenuAction::ReplaceSelected(module_name) => {
                let target = module_name.clone();
                commands.queue(move |world: &mut World| {
                    crate::ui::selection_tools::execute_replace_selected_nodes(world, target);
                });
            }
            ContextMenuAction::OpenReplaceForNode(entity) => {
                let node_ent = *entity;
                commands.queue(move |world: &mut World| {
                    let prev: Vec<Entity> = world
                        .query_filtered::<Entity, With<crate::ui::widgets::Selected>>()
                        .iter(world)
                        .collect();
                    for e in prev {
                        world.entity_mut(e).remove::<crate::ui::widgets::Selected>();
                    }
                    if world.entities().contains(node_ent) {
                        world
                            .entity_mut(node_ent)
                            .insert(crate::ui::widgets::Selected);
                    }
                    crate::ui::selection_tools::open_replace_selected_modal(world);
                });
                return;
            }
            ContextMenuAction::SetCategoryFilter(cat) => {
                if params.state.category_filter != *cat {
                    params.state.category_filter = *cat;
                    params.state.selected_index = 0;
                }
                return;
            }
            ContextMenuAction::ClearSearch => {
                if !params.state.search_query.is_empty() {
                    params.state.search_query.clear();
                    params.state.selected_index = 0;
                }
                return;
            }
            ContextMenuAction::DuplicateNode(node_id) => {
                handle_duplicate_node(&mut commands, &params, use_undo, *node_id);
            }
            ContextMenuAction::ToggleBypassNode(node_id, entity) => {
                let nid = *node_id;
                let ent = *entity;
                commands.queue(move |world: &mut World| {
                    let was_bypassed = world
                        .get::<crate::ui::widgets::blocks_lens::NodeBypassed>(ent)
                        .is_some();
                    let cmd = crate::ui::selection_tools::ToggleNodeBypassCommand::new(
                        nid,
                        was_bypassed,
                        !was_bypassed,
                    );
                    if world.contains_resource::<crate::ui::undo::UndoStack>() {
                        world.resource_scope(
                            |world, mut stack: Mut<crate::ui::undo::UndoStack>| {
                                stack.push(cmd, world);
                            },
                        );
                    } else {
                        let mut c = cmd;
                        c.execute(world);
                    }
                });
            }
            ContextMenuAction::ToggleCollapseNode(node_id, entity) => {
                let nid = *node_id;
                let ent = *entity;
                commands.queue(move |world: &mut World| {
                    if !world.entities().contains(ent) {
                        return;
                    }
                    let next_collapsed = world
                        .get::<crate::ui::widgets::node::NodeCollapsed>(ent)
                        .is_none();
                    if next_collapsed {
                        world
                            .entity_mut(ent)
                            .insert(crate::ui::widgets::node::NodeCollapsed);
                    } else {
                        world
                            .entity_mut(ent)
                            .remove::<crate::ui::widgets::node::NodeCollapsed>();
                    }
                    if let Some(mut st) =
                        world.get_resource_mut::<crate::core::state::TonaRackState>()
                        && let Some(nd) = st.nodes.get_mut(&nid.0)
                    {
                        nd.metadata
                            .insert(crate::core::metadata::IsCollapsed(next_collapsed));
                    }
                });
            }
            ContextMenuAction::OpenModuleDocs { title, markdown } => {
                let doc_title = title.clone();
                let doc_md = markdown.clone();
                commands.queue(move |world: &mut World| {
                    crate::ui::top_panel::close_other_modals_world(world);
                    let overlay_cam = world
                        .query_filtered::<Entity, With<crate::ui::editor::OverlayCamera>>()
                        .iter(world)
                        .next();
                    let asset_server = world.get_resource::<AssetServer>().cloned();
                    if let (Some(cam), Some(assets)) = (overlay_cam, asset_server) {
                        let mut queue = bevy::ecs::world::CommandQueue::default();
                        let mut inner = Commands::new(&mut queue, world);
                        crate::ui::widgets::documentation_modal::spawn_documentation_modal(
                            &mut inner, &assets, &doc_title, &doc_md, cam,
                        );
                        queue.apply(world);
                    }
                });
            }
            ContextMenuAction::DeleteNode(node_id, entity) => {
                handle_delete_node(&mut commands, &mut params, use_undo, node_id, *entity);
            }
            ContextMenuAction::DeleteWire(wire_entity) => {
                handle_delete_wire(&mut commands, &mut params, use_undo, *wire_entity);
            }
            ContextMenuAction::DisconnectPort(node_id, pin) => {
                handle_disconnect_port(&mut commands, &mut params, use_undo, node_id, pin);
            }
            ContextMenuAction::MidiLearn(node_id, param_name) => {
                handle_midi_learn(&mut commands, node_id, param_name);
            }
            ContextMenuAction::ToggleModalExpand => {
                params.state.expanded_size = !params.state.expanded_size;
                return;
            }
            ContextMenuAction::CloseMenu => {}
        }

        params.state.is_open = false;
    }
}

fn handle_spawn_node(
    commands: &mut Commands,
    params: &mut ContextMenuInteractionParams,
    use_undo: bool,
    module_name: &str,
) {
    info!("Spawning {}", module_name);
    let Some(parent) = params.world_query.iter().next() else {
        return;
    };
    let spawn_pos = params.state.world_position;

    if use_undo {
        let node_id = crate::audio::graph::NodeId::default();
        let module_name = module_name.to_string();
        let cmd =
            crate::ui::undo::AddNodeCommand::new(node_id, module_name, spawn_pos, Some(parent));
        commands.queue(Box::new(move |world: &mut World| {
            world.resource_scope(|world, mut stack: Mut<crate::ui::undo::UndoStack>| {
                stack.push(cmd, world);
            });
        }));
    } else {
        crate::ui::ui_actions::spawn_node_dynamic(
            commands,
            &params.asset_server,
            &params.registry,
            &mut params.tonarack_state,
            crate::ui::ui_actions::DynamicNodeParams {
                name: module_name,
                pos: spawn_pos,
                options: crate::ui::ui_actions::SpawnNodeOptions {
                    parent: Some(parent),
                    ..default()
                },
            },
        );
    }
}

fn handle_delete_node(
    commands: &mut Commands,
    params: &mut ContextMenuInteractionParams,
    use_undo: bool,
    node_id: &crate::audio::graph::NodeId,
    entity: Entity,
) {
    info!("Deleting Node {:?} (Entity {:?})", node_id, entity);
    if use_undo {
        let module_name = params.tonarack_state.nodes.get(&node_id.0).map_or_else(
            || {
                warn!(
                    "Could not find module name for node {:?}, undo may fail",
                    node_id
                );
                "Unknown".to_string()
            },
            |data| data.state.module_name().to_string(),
        );
        let world_entity = params.world_query.iter().next();
        let cmd = crate::ui::undo::RemoveNodeCommand::new(*node_id, module_name, world_entity);
        commands.queue(Box::new(move |world: &mut World| {
            world.resource_scope(|world, mut stack: Mut<crate::ui::undo::UndoStack>| {
                stack.push(cmd, world);
            });
        }));
    } else {
        crate::ui::ui_actions::remove_node(
            commands,
            &mut params.audio_graph,
            &mut params.tonarack_state,
            node_id,
            Some(entity),
            &params.children_query,
        );
    }
}

fn handle_delete_wire(
    commands: &mut Commands,
    params: &mut ContextMenuInteractionParams,
    use_undo: bool,
    wire_entity: Entity,
) {
    info!("Deleting Wire {:?}", wire_entity);
    if let Ok(cable) = params.cable_query.get(wire_entity)
        && let (Some(sn), Some(sp), Some(tn), Some(tp)) = (
            cable.source_node,
            &cable.source_pin,
            cable.target_node,
            &cable.target_pin,
        )
    {
        if use_undo {
            let cmd = crate::ui::undo::RemoveConnectionCommand::new(sn, sp.clone(), tn, tp.clone());
            commands.queue(Box::new(move |world: &mut World| {
                world.resource_scope(|world, mut stack: Mut<crate::ui::undo::UndoStack>| {
                    stack.push(cmd, world);
                });
            }));
        } else {
            crate::ui::ui_actions::remove_connection(
                &mut params.audio_graph,
                &mut params.tonarack_state,
                &sn,
                sp,
                &tn,
                tp,
            );
        }
    }
}

#[derive(Debug)]
struct DuplicateNodeCommand {
    new_id: crate::audio::graph::NodeId,
    module_name: String,
    json: String,
    spawn_pos: Vec2,
    parent: Option<Entity>,
}

impl crate::ui::undo::UndoCommand for DuplicateNodeCommand {
    fn node_id(&self) -> Option<crate::audio::graph::NodeId> {
        Some(self.new_id)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn execute(&mut self, world: &mut World) {
        let parent = self.parent.filter(|&e| world.entities().contains(e));
        let new_id = self.new_id;
        let module_name = self.module_name.clone();
        let json = self.json.clone();
        let spawn_pos = self.spawn_pos;
        world.resource_scope(|world, registry: Mut<ModuleRegistry>| {
            world.resource_scope(|world, mut state: Mut<crate::core::state::TonaRackState>| {
                world.resource_scope(|world, asset_server: Mut<AssetServer>| {
                    let mut queue = bevy::ecs::world::CommandQueue::default();
                    let mut cmds = Commands::new(&mut queue, world);
                    match crate::core::state::NodeData::from_json_with_registry(&json, &registry) {
                        Ok(mut data) => {
                            data.position = spawn_pos;
                            data.group_id = None;
                            state.nodes.insert(new_id.0, data);
                            if let Some(data_ref) = state.nodes.get(&new_id.0) {
                                crate::ui::ui_actions::spawn_node_core(
                                    &mut cmds,
                                    &asset_server,
                                    crate::ui::ui_actions::SpawnNodeParams::<
                                        std::collections::hash_map::RandomState,
                                    > {
                                        registry: &registry,
                                        name: &module_name,
                                        display_name: data_ref.name.as_deref(),
                                        pos: spawn_pos,
                                        node_id: new_id,
                                        parent,
                                        initial_settings: None,
                                        node_data: Some(data_ref),
                                    },
                                );
                            }
                        }
                        Err(err) => {
                            warn!("Failed duplicating node snapshot for {module_name}: {err}");
                        }
                    }
                    queue.apply(world);
                });
            });
        });
    }
    fn undo(&mut self, world: &mut World) {
        crate::ui::undo::despawn_node_and_prune_wires(world, self.new_id);
    }
    fn description(&self) -> String {
        format!("Duplicate {}", self.module_name)
    }
}

fn handle_duplicate_node(
    commands: &mut Commands,
    params: &ContextMenuInteractionParams,
    use_undo: bool,
    source_id: crate::audio::graph::NodeId,
) {
    let Some(parent) = params.world_query.iter().next() else {
        return;
    };
    let Some(source_data) = params.tonarack_state.nodes.get(&source_id.0) else {
        return;
    };
    let module_name = source_data.state.module_name().to_string();
    let spawn_pos = source_data.position + DUPLICATE_NODE_OFFSET;
    let json = match serde_json::to_string(source_data) {
        Ok(s) => s,
        Err(err) => {
            warn!("Failed serializing node {source_id:?} for duplicate: {err}");
            return;
        }
    };
    let cmd = Box::new(DuplicateNodeCommand {
        new_id: crate::audio::graph::NodeId::new(),
        module_name,
        json,
        spawn_pos,
        parent: Some(parent),
    });
    commands.queue(move |world: &mut World| {
        if use_undo && world.contains_resource::<crate::ui::undo::UndoStack>() {
            world.resource_scope(|world, mut stack: Mut<crate::ui::undo::UndoStack>| {
                stack.push(cmd, world);
            });
        } else {
            let mut c = cmd;
            c.execute(world);
        }
    });
}

fn handle_disconnect_port(
    commands: &mut Commands,
    params: &mut ContextMenuInteractionParams,
    use_undo: bool,
    node_id: &crate::audio::graph::NodeId,
    pin: &str,
) {
    info!("Disconnecting Port {:?} on Node {:?}", pin, node_id);
    let wires_to_remove: Vec<_> = params
        .audio_graph
        .wires
        .iter()
        .filter(|wire| {
            (wire.source_node == *node_id && wire.source_pin == *pin)
                || (wire.target_node == *node_id && wire.target_pin == *pin)
        })
        .cloned()
        .collect();

    if wires_to_remove.is_empty() {
        return;
    }

    if use_undo {
        let cmd = crate::ui::selection_tools::BatchRemoveConnectionsCommand::new(wires_to_remove);
        commands.queue(Box::new(move |world: &mut World| {
            world.resource_scope(|world, mut stack: Mut<crate::ui::undo::UndoStack>| {
                stack.push(cmd, world);
            });
        }));
    } else {
        for wire in wires_to_remove {
            crate::ui::ui_actions::remove_connection(
                &mut params.audio_graph,
                &mut params.tonarack_state,
                &wire.source_node,
                &wire.source_pin,
                &wire.target_node,
                &wire.target_pin,
            );
        }
    }
}

fn handle_midi_learn(
    commands: &mut Commands,
    node_id: &crate::audio::graph::NodeId,
    param_name: &str,
) {
    info!(
        "MIDI Learn initiated for Node {:?}, Param {}",
        node_id, param_name
    );
    let n_id = *node_id;
    let p_name = param_name.to_string();
    commands.queue(Box::new(move |world: &mut World| {
        if let Some(mut learn_state) =
            world.get_resource_mut::<crate::audio::midi_mapping::MidiLearnState>()
        {
            learn_state.is_learning = true;
            learn_state.target_node = Some(n_id.into());
            learn_state.target_param =
                Some(audio_engine::data_model::arranger::ParameterId::Custom(
                    std::borrow::Cow::Owned(p_name),
                ));
        } else {
            warn!("MidiLearnState resource not found — MIDI learn unavailable");
        }
    }));
}
