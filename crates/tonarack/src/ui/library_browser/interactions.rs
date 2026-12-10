//! Search, Escape/backdrop dismissal, category filter, and card hover handlers for `LibraryBrowserModal`.

use bevy::{
    ecs::system::SystemParam,
    input::{ButtonState, keyboard::Key},
    prelude::*,
};
use vut::Interaction;

use super::{
    ActiveCategoryFilter, CARD_BG_HOVER, CARD_BG_PRESSED, CARD_BG_REST, CHIP_ACTIVE_BG,
    CHIP_ACTIVE_TEXT, CHIP_HOVER_BG, CHIP_REST_BG, CLOSE_BTN_BG_HOVER, CLOSE_BTN_BG_REST,
    CloseLibraryButton, LibraryBrowserModal, LibraryBrowserWindow, LibraryCardCategoryBadge,
    LibraryCardTitle, LibraryCategoryFilterButton, LibraryEscapeCleared, LibraryPresetCountBadge,
    LibraryPresetItem, LibraryPresetsGridContainer, LibraryPresetsScrollArea,
    LibrarySearchClearButton, LibrarySearchFocus, LibrarySearchInput, LibrarySearchQuery,
    LibrarySearchText, PresetCategoryFilter, SEARCH_BG_FOCUS, SEARCH_BG_REST, SEARCH_BORDER_FOCUS,
    SEARCH_BORDER_REST, SEARCH_PLACEHOLDER,
    hud_scale::{LibraryScrollBaseHeight, MAX_MODAL_UI_SCALE, MIN_MODAL_UI_SCALE},
    presets_grid_content_height,
};
use crate::ui::{
    library::{LoadPresetEvent, commands_despawn_recursive},
    theme::{ThemePalette, WorkspaceThemeMode},
    widgets::scroll_container::ScrollContainer,
};

type ItemQueryData = (
    &'static Interaction,
    &'static LibraryPresetItem,
    &'static mut BackgroundColor,
    &'static mut BorderColor,
    &'static Children,
);
type ItemQueryFilter = (
    Changed<Interaction>,
    Without<CloseLibraryButton>,
    Without<LibraryCardCategoryBadge>,
    Without<LibrarySearchInput>,
    Without<LibrarySearchClearButton>,
);
type LibraryItemQuery<'w, 's> = Query<'w, 's, ItemQueryData, ItemQueryFilter>;

type CloseButtonQueryData = (
    &'static Interaction,
    &'static mut BackgroundColor,
    &'static mut BorderColor,
    &'static Children,
);
type CloseButtonQueryFilter = (
    With<CloseLibraryButton>,
    Changed<Interaction>,
    Without<LibraryCardCategoryBadge>,
    Without<LibrarySearchInput>,
    Without<LibrarySearchClearButton>,
);
type CloseButtonQuery<'w, 's> = Query<'w, 's, CloseButtonQueryData, CloseButtonQueryFilter>;

type FilterButtonQueryData = (
    &'static Interaction,
    &'static LibraryCategoryFilterButton,
    &'static mut BackgroundColor,
    &'static mut BorderColor,
    &'static Children,
);
type FilterButtonQuery<'w, 's> = Query<
    'w,
    's,
    FilterButtonQueryData,
    (
        Without<CloseLibraryButton>,
        Without<LibraryPresetItem>,
        Without<LibraryCardCategoryBadge>,
        Without<LibrarySearchInput>,
        Without<LibrarySearchClearButton>,
    ),
>;

type BadgeStyleQueryData = (&'static mut BackgroundColor, &'static mut BorderColor);
type BadgeStyleQueryFilter = (
    With<LibraryCardCategoryBadge>,
    Without<LibraryPresetItem>,
    Without<CloseLibraryButton>,
);
type BadgeStyleQuery<'w, 's> = Query<'w, 's, BadgeStyleQueryData, BadgeStyleQueryFilter>;

type ScrollAreaMutQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ScrollContainer,
        &'static mut LibraryScrollBaseHeight,
    ),
    With<LibraryPresetsScrollArea>,
>;

type FilterChangedQuery<'w, 's> = Query<
    'w,
    's,
    (),
    (
        Or<(Changed<Interaction>, Added<LibraryCategoryFilterButton>)>,
        With<LibraryCategoryFilterButton>,
    ),
>;

type ExpandBtnFilter = (
    Changed<Interaction>,
    With<super::ExpandLibraryButton>,
    Without<CloseLibraryButton>,
    Without<LibraryPresetItem>,
    Without<LibraryCategoryFilterButton>,
    Without<LibraryCardCategoryBadge>,
    Without<crate::ui::top_panel::ThemeToggleButton>,
);
type ExpandBtnQuery<'w, 's> =
    Query<'w, 's, (&'static Interaction, &'static mut BackgroundColor), ExpandBtnFilter>;

type ThemeToggleBtnFilter = (
    Changed<Interaction>,
    With<crate::ui::top_panel::ThemeToggleButton>,
    Without<super::ExpandLibraryButton>,
    Without<CloseLibraryButton>,
    Without<LibraryPresetItem>,
    Without<LibraryCategoryFilterButton>,
    Without<LibraryCardCategoryBadge>,
);
type ThemeToggleBtnQuery<'w, 's> =
    Query<'w, 's, (&'static Interaction, &'static mut BackgroundColor), ThemeToggleBtnFilter>;

#[cfg(feature = "std")]
type SavedCardNodeQuery<'w, 's> = Query<
    'w,
    's,
    (&'static super::LibrarySavedPresetItem, &'static mut Node),
    (
        Without<LibraryPresetItem>,
        Without<LibraryPresetsGridContainer>,
        Without<super::EmptySavedPresetsHint>,
    ),
>;

#[cfg(feature = "std")]
type EmptySavedHintQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Node,
    (
        With<super::EmptySavedPresetsHint>,
        Without<LibraryPresetItem>,
        Without<LibraryPresetsGridContainer>,
    ),
>;

/// System parameters bundled for the library browser interaction handler.
#[derive(SystemParam, Debug)]
pub struct LibraryBrowserInteractionParams<'w, 's> {
    pub filter_btn_query: FilterButtonQuery<'w, 's>,
    pub filter_changed_query: FilterChangedQuery<'w, 's>,
    pub card_node_query: Query<'w, 's, (&'static LibraryPresetItem, &'static mut Node)>,
    #[cfg(feature = "std")]
    pub saved_card_node_query: SavedCardNodeQuery<'w, 's>,
    #[cfg(feature = "std")]
    pub empty_saved_hint_q: EmptySavedHintQuery<'w, 's>,
    pub text_color_query: Query<'w, 's, &'static mut TextColor, Without<LibraryCardTitle>>,
    pub card_title_query: Query<'w, 's, &'static mut TextColor, With<LibraryCardTitle>>,
    pub count_badge_query: Query<'w, 's, &'static mut Text, With<LibraryPresetCountBadge>>,
    pub scroll_query: ScrollAreaMutQuery<'w, 's>,
    pub badge_style_query: BadgeStyleQuery<'w, 's>,
    pub grid_container_query: Query<
        'w,
        's,
        &'static mut Node,
        (
            With<LibraryPresetsGridContainer>,
            Without<LibraryPresetItem>,
        ),
    >,
    pub children_query: Query<'w, 's, &'static Children>,
    pub dialog_query: Query<'w, 's, &'static Interaction, With<LibraryBrowserWindow>>,
    pub keyboard: Option<Res<'w, ButtonInput<KeyCode>>>,
    pub touches: Option<Res<'w, Touches>>,
    pub pending_touch_preset: Local<'s, Option<crate::ui::library::Preset>>,
    pub expand_btn_q: ExpandBtnQuery<'w, 's>,
    pub theme_toggle_btn_q: ThemeToggleBtnQuery<'w, 's>,
    pub svg_icon_q: Query<
        'w,
        's,
        (
            &'static mut crate::ui::widgets::svg_icons::SvgIcon,
            Has<super::ExpandLibraryIcon>,
        ),
    >,
    pub size_state: Option<ResMut<'w, super::LibrarySizeState>>,
    pub ui_scale: Option<Res<'w, UiScale>>,
    pub theme_mode: Option<Res<'w, crate::ui::theme::WorkspaceThemeMode>>,
}

type SearchBarQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        &'static mut BackgroundColor,
        &'static mut BorderColor,
    ),
    With<LibrarySearchInput>,
>;

type ClearBtnQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        &'static mut Node,
        &'static mut BackgroundColor,
    ),
    (With<LibrarySearchClearButton>, Without<LibrarySearchInput>),
>;

type SearchModalQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Ref<'static, Interaction>,
        &'static mut LibrarySearchQuery,
        &'static mut LibrarySearchFocus,
        Option<&'static mut LibraryEscapeCleared>,
    ),
    With<LibraryBrowserModal>,
>;

type SearchDismissParams<'w, 's> = (
    Option<Res<'w, ButtonInput<KeyCode>>>,
    Query<'w, 's, &'static Interaction, With<LibraryBrowserWindow>>,
    Query<'w, 's, &'static Children>,
    Option<Res<'w, crate::ui::theme::WorkspaceThemeMode>>,
    Option<ResMut<'w, crate::ui::keybindings::EscapeKeyLatch>>,
);

/// Handles Preset Library search bar typing, clear button, `Escape`, and backdrop-click close.
pub fn handle_library_browser_search_input(
    mut commands: Commands,
    mut search_bar_query: SearchBarQuery,
    mut clear_btn_query: ClearBtnQuery,
    mut modal_query: SearchModalQuery,
    mut text_query: Query<(&mut Text, &mut TextColor), With<LibrarySearchText>>,
    mut char_input_events: Option<MessageReader<bevy::input::keyboard::KeyboardInput>>,
    (keyboard, dialog_q, children_q, theme_mode, mut escape_latch): SearchDismissParams,
) {
    // Deduplicate if multiple modal instances were spawned back-to-back.
    let mut modal_entities: Vec<Entity> = modal_query.iter().map(|(e, ..)| e).collect();
    if modal_entities.is_empty() {
        return;
    }
    if modal_entities.len() > 1 {
        let keep = modal_entities.pop();
        for stale in modal_entities {
            if Some(stale) != keep {
                commands_despawn_recursive(stale, &mut commands, &children_q);
            }
        }
        return;
    }

    let Ok((modal_entity, modal_interaction, mut query, mut focus, mut esc_cleared)) =
        modal_query.single_mut()
    else {
        return;
    };
    if let Some(ref mut flag) = esc_cleared {
        flag.0 = false;
    }

    // Close modal on backdrop click outside the inner dialog card.
    let dialog_active = dialog_q
        .iter()
        .any(|i| matches!(*i, Interaction::Pressed | Interaction::Hovered));
    let search_clicked = search_bar_query
        .iter()
        .any(|(i, _, _)| *i == Interaction::Pressed);
    let mode = WorkspaceThemeMode::resolve(theme_mode.as_deref());
    let theme_switched = theme_mode.as_ref().is_some_and(DetectChanges::is_changed);
    let palette = mode.palette();
    let clear_clicked = update_clear_button_bg(&mut clear_btn_query, &palette);

    if modal_interaction.is_changed()
        && *modal_interaction == Interaction::Pressed
        && !dialog_active
        && !search_clicked
        && !clear_clicked
    {
        commands_despawn_recursive(modal_entity, &mut commands, &children_q);
        return;
    }

    if clear_clicked && !query.0.is_empty() {
        query.0.clear();
    }
    if (clear_clicked || search_clicked) && !focus.0 {
        focus.0 = true;
    }

    let mut escape_pressed = keyboard
        .as_ref()
        .is_some_and(|kb| kb.just_pressed(KeyCode::Escape));
    let modifier_held = keyboard.as_ref().is_some_and(|kb| {
        kb.any_pressed([
            KeyCode::ControlLeft,
            KeyCode::ControlRight,
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
            KeyCode::AltLeft,
            KeyCode::AltRight,
        ])
    });
    let mut query_changed = clear_clicked
        | apply_search_keyboard_events(
            &mut char_input_events,
            &mut query,
            &mut focus,
            &mut escape_pressed,
            modifier_held,
        );

    if escape_pressed {
        if let Some(ref mut latch) = escape_latch {
            latch.consume();
        }
        if query.0.is_empty() {
            commands_despawn_recursive(modal_entity, &mut commands, &children_q);
            return;
        }
        query.0.clear();
        if let Some(ref mut flag) = esc_cleared {
            flag.0 = true;
        }
        query_changed = true;
    }

    sync_search_bar_visuals(
        SearchBarVisualState {
            focused: focus.0,
            query: &query.0,
            update_text: query_changed || query.is_changed() || theme_switched,
            mode,
        },
        &mut search_bar_query,
        &mut clear_btn_query,
        &mut text_query,
    );
}

fn update_clear_button_bg(clear_btn_query: &mut ClearBtnQuery, palette: &ThemePalette) -> bool {
    let mut clear_clicked = false;
    for (interaction, _, mut bg) in clear_btn_query {
        let target = match *interaction {
            Interaction::Pressed => {
                clear_clicked = true;
                palette.top_bar_btn_pressed
            }
            Interaction::Hovered => palette.chassis_keycap_hover,
            Interaction::None => palette.chassis_keycap,
        };
        if bg.0 != target {
            bg.0 = target;
        }
    }
    clear_clicked
}

fn apply_search_keyboard_events(
    char_input_events: &mut Option<MessageReader<bevy::input::keyboard::KeyboardInput>>,
    query: &mut Mut<LibrarySearchQuery>,
    focus: &mut Mut<LibrarySearchFocus>,
    escape_pressed: &mut bool,
    modifier_held: bool,
) -> bool {
    let Some(events) = char_input_events.as_mut() else {
        return false;
    };
    let mut query_changed = false;
    for event in events.read() {
        if event.state != ButtonState::Pressed {
            continue;
        }
        if event.key_code == KeyCode::Escape || matches!(event.logical_key, Key::Escape) {
            *escape_pressed = true;
            continue;
        }
        if !focus.as_ref().0 {
            continue;
        }
        match event.key_code {
            KeyCode::Backspace => {
                if !query.as_ref().0.is_empty() && query.0.pop().is_some() {
                    query_changed = true;
                }
                continue;
            }
            KeyCode::Enter if focus.as_ref().0 => {
                focus.0 = false;
                continue;
            }
            _ => {}
        }
        if !modifier_held
            && let Some(text) = vut::widgets::text_input::extract_keyboard_input_text(event)
        {
            for c in text.chars() {
                if !c.is_control() {
                    query.0.push(c);
                    query_changed = true;
                }
            }
        }
    }
    query_changed
}

struct SearchBarVisualState<'a> {
    focused: bool,
    query: &'a str,
    update_text: bool,
    mode: WorkspaceThemeMode,
}

fn sync_search_bar_visuals(
    state: SearchBarVisualState<'_>,
    search_bar_query: &mut SearchBarQuery,
    clear_btn_query: &mut ClearBtnQuery,
    text_query: &mut Query<(&mut Text, &mut TextColor), With<LibrarySearchText>>,
) {
    // Update crisp inset search bar fill and focus border from focus state & workspace theme.
    let palette = state.mode.palette();
    let target_search_bg = if state.mode.is_dark() {
        if state.focused {
            palette.card_surface_bg
        } else {
            palette.search_well_bg
        }
    } else if state.focused {
        SEARCH_BG_FOCUS
    } else {
        SEARCH_BG_REST
    };
    let target_search_border = BorderColor::from(if state.focused {
        SEARCH_BORDER_FOCUS
    } else if state.mode.is_dark() {
        palette.chassis_seam
    } else {
        SEARCH_BORDER_REST
    });
    for (_, mut bg, mut border) in search_bar_query {
        if bg.0 != target_search_bg {
            bg.0 = target_search_bg;
        }
        if *border != target_search_border {
            *border = target_search_border;
        }
    }

    let desired_clear_display = if state.query.is_empty() {
        Display::None
    } else {
        Display::Flex
    };
    for (_, mut clear_node, _) in clear_btn_query {
        if clear_node.display != desired_clear_display {
            clear_node.display = desired_clear_display;
        }
    }

    if state.update_text {
        for (mut text, mut text_color) in text_query {
            if state.query.is_empty() {
                if text.0 != SEARCH_PLACEHOLDER {
                    SEARCH_PLACEHOLDER.clone_into(&mut text.0);
                }
                if text_color.0 != palette.ink_muted {
                    *text_color = TextColor(palette.ink_muted);
                }
            } else {
                if text.0 != state.query {
                    state.query.clone_into(&mut text.0);
                }
                if text_color.0 != palette.ink_primary {
                    *text_color = TextColor(palette.ink_primary);
                }
            }
        }
    }
}

type LibraryModalStateQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Ref<'static, Interaction>,
        &'static mut ActiveCategoryFilter,
        Ref<'static, LibrarySearchQuery>,
        &'static LibrarySearchFocus,
        Option<&'static LibraryEscapeCleared>,
    ),
    With<LibraryBrowserModal>,
>;

/// Handles Close/Escape/backdrop dismiss, monochrome/active filter chips, and preset card clicks.
pub fn handle_library_browser_interactions(
    mut commands: Commands,
    mut close_query: CloseButtonQuery,
    mut item_query: LibraryItemQuery,
    mut params: LibraryBrowserInteractionParams,
    mut modal_query: LibraryModalStateQuery,
    mut preset_events: MessageWriter<LoadPresetEvent>,
    mut escape_latch: Option<ResMut<crate::ui::keybindings::EscapeKeyLatch>>,
) {
    if modal_query.is_empty() {
        return;
    }

    // 0. Unfocused Escape and outside backdrop click dismissal (also active in standalone tests).
    // If `handle_library_browser_search_input` already cleared a non-empty search query on this
    // same frame (`LibraryEscapeCleared(true)`), keep the modal open until a second `Escape`.
    let escape_pressed = params
        .keyboard
        .as_ref()
        .is_some_and(|kb| kb.just_pressed(KeyCode::Escape));
    let dialog_active = params
        .dialog_query
        .iter()
        .any(|i| matches!(*i, Interaction::Pressed | Interaction::Hovered));
    let mut dismiss_modal = false;
    for (_, modal_inter, _, search_query, _, esc_cleared) in &modal_query {
        let cleared_this_frame = esc_cleared.is_some_and(|flag| flag.0);
        if escape_pressed && search_query.0.is_empty() && !cleared_this_frame {
            if let Some(ref mut latch) = escape_latch {
                latch.consume();
            }
            dismiss_modal = true;
            break;
        }
        if modal_inter.is_changed() && *modal_inter == Interaction::Pressed && !dialog_active {
            dismiss_modal = true;
            break;
        }
    }
    if dismiss_modal {
        for (entity, ..) in &modal_query {
            commands_despawn_recursive(entity, &mut commands, &params.children_query);
        }
        return;
    }

    let mode = crate::ui::theme::WorkspaceThemeMode::resolve(params.theme_mode.as_deref());
    let palette = mode.palette();
    let close_hover_bg = if mode.is_dark() {
        palette.chassis_keycap_hover
    } else {
        CLOSE_BTN_BG_HOVER
    };

    // 1. Close button press & calm hover styling
    for (interaction, mut bg_color, mut border_color, children) in &mut close_query {
        match *interaction {
            Interaction::Pressed => {
                for (entity, ..) in &modal_query {
                    commands_despawn_recursive(entity, &mut commands, &params.children_query);
                }
                return;
            }
            Interaction::Hovered => {
                *bg_color = BackgroundColor(close_hover_bg);
                *border_color = BorderColor::from(Color::NONE);
                for child in children.iter() {
                    if let Ok((mut icon, _)) = params.svg_icon_q.get_mut(child) {
                        icon.color = palette.ink_primary;
                    }
                }
            }
            Interaction::None => {
                *bg_color = BackgroundColor(CLOSE_BTN_BG_REST);
                *border_color = BorderColor::from(Color::NONE);
                for child in children.iter() {
                    if let Ok((mut icon, _)) = params.svg_icon_q.get_mut(child) {
                        icon.color = palette.ink_secondary;
                    }
                }
            }
        }
    }

    // 1a. Theme toggle button hover feedback inside modal header
    for (interaction, mut bg_color) in &mut params.theme_toggle_btn_q {
        let target = match *interaction {
            Interaction::Pressed => palette.top_bar_btn_pressed,
            Interaction::Hovered => close_hover_bg,
            Interaction::None => CLOSE_BTN_BG_REST,
        };
        if bg_color.0 != target {
            bg_color.0 = target;
        }
    }

    // 1b. Expand / restore modal size toggle button
    for (interaction, mut bg_color) in &mut params.expand_btn_q {
        match *interaction {
            Interaction::Pressed => {
                if let Some(ref mut sz) = params.size_state {
                    sz.expanded = !sz.expanded;
                    let kind = if sz.expanded {
                        crate::ui::widgets::svg_icons::SvgIconKind::ShrinkCorners
                    } else {
                        crate::ui::widgets::svg_icons::SvgIconKind::ExpandCorners
                    };
                    for (mut icon, is_expand) in &mut params.svg_icon_q {
                        if is_expand {
                            icon.kind = kind;
                        }
                    }
                }
                *bg_color = BackgroundColor(close_hover_bg);
            }
            Interaction::Hovered => {
                *bg_color = BackgroundColor(close_hover_bg);
            }
            Interaction::None => {
                *bg_color = BackgroundColor(CLOSE_BTN_BG_REST);
            }
        }
    }

    // 2. Category filter clicks (monochrome borderless at rest, warm amber only when selected)
    let mut selected_filter = None;
    if !params.filter_changed_query.is_empty() {
        for (interaction, filter_btn, _, _, _) in &params.filter_btn_query {
            if *interaction == Interaction::Pressed {
                selected_filter = Some(filter_btn.0);
                break;
            }
        }
    }

    let mut active_filter = PresetCategoryFilter::All;
    let mut query_changed = false;
    let mut filter_changed = false;
    let mut search_query_lower = String::new();
    for (_, _, mut current_filter, search_query, _, _) in &mut modal_query {
        if let Some(new_filter) = selected_filter
            && current_filter.0 != new_filter
        {
            current_filter.0 = new_filter;
            filter_changed = true;
        } else if current_filter.is_changed() {
            filter_changed = true;
        }
        active_filter = current_filter.0;
        if search_query.is_changed() {
            query_changed = true;
        }
        if filter_changed || query_changed {
            search_query_lower = search_query.0.trim().to_ascii_lowercase();
        }
    }

    let theme_switched = params
        .theme_mode
        .as_ref()
        .is_some_and(DetectChanges::is_changed);
    if filter_changed || theme_switched || !params.filter_changed_query.is_empty() {
        sync_category_chip_visuals(
            active_filter,
            mode,
            &mut params.filter_btn_query,
            &mut params.text_color_query,
        );
    }

    if filter_changed || query_changed {
        apply_preset_filter(&mut params, active_filter, &search_query_lower);
    }

    // 2b. Pressing Enter with an active non-empty search query loads the top matching factory preset.
    let enter_pressed = params
        .keyboard
        .as_ref()
        .is_some_and(|kb| kb.just_pressed(KeyCode::Enter));
    if enter_pressed {
        let trimmed_lower = modal_query
            .iter()
            .next()
            .map_or_else(String::new, |(_, _, _, q, _, _)| {
                q.0.trim().to_ascii_lowercase()
            });
        if !trimmed_lower.is_empty() {
            let top_match = super::LIBRARY_PRESETS.iter().copied().find(|&p| {
                active_filter.matches(p)
                    && (p.name().to_ascii_lowercase().contains(&trimmed_lower)
                        || p.category().to_ascii_lowercase().contains(&trimmed_lower))
            });
            if let Some(chosen) = top_match {
                info!("Library Browser (Enter): Selected {}", chosen.name());
                preset_events.write(LoadPresetEvent(chosen));
                for (entity, ..) in &modal_query {
                    commands_despawn_recursive(entity, &mut commands, &params.children_query);
                }
                return;
            }
        }
    }

    let (card_rest_bg, card_hover_bg, card_pressed_bg) = if mode.is_dark() {
        (
            palette.card_surface_bg,
            palette.card_hover_bg,
            palette.chassis_keycap_hover,
        )
    } else {
        (CARD_BG_REST, CARD_BG_HOVER, CARD_BG_PRESSED)
    };

    // 3. Borderless tonal preset card hover & selection (touch-scroll safe)
    let touch_down = params
        .touches
        .as_deref()
        .is_some_and(|t| t.iter().next().is_some());
    let touch_released = params
        .touches
        .as_deref()
        .is_some_and(Touches::any_just_released);
    let scrolled_far = params
        .scroll_query
        .iter()
        .any(|(sc, _)| sc.exceeded_tap_slop());
    if scrolled_far {
        *params.pending_touch_preset = None;
    }
    if touch_released
        && !scrolled_far
        && let Some(chosen) = params.pending_touch_preset.take()
    {
        info!("Library Browser (touch): Selected {}", chosen.name());
        preset_events.write(LoadPresetEvent(chosen));
        for (entity, ..) in &modal_query {
            commands_despawn_recursive(entity, &mut commands, &params.children_query);
        }
        return;
    }
    if !touch_down {
        *params.pending_touch_preset = None;
    }

    for (interaction, item, mut bg_color, mut border_color, children) in &mut item_query {
        match *interaction {
            Interaction::Pressed => {
                *bg_color = BackgroundColor(card_pressed_bg);
                *border_color = BorderColor::from(Color::NONE);
                if touch_down {
                    if !scrolled_far {
                        *params.pending_touch_preset = Some(item.0);
                    }
                } else if !scrolled_far {
                    info!("Library Browser: Selected {}", item.0.name());
                    preset_events.write(LoadPresetEvent(item.0));
                    for (entity, ..) in &modal_query {
                        commands_despawn_recursive(entity, &mut commands, &params.children_query);
                    }
                    return;
                }
            }
            Interaction::Hovered => {
                if bg_color.0 != card_hover_bg {
                    bg_color.0 = card_hover_bg;
                }
                if *border_color != BorderColor::from(Color::NONE) {
                    *border_color = BorderColor::from(Color::NONE);
                }
                for child in children.iter() {
                    clear_child_badge_style(child, &mut params.badge_style_query);
                    if let Ok(mut title_color) = params.card_title_query.get_mut(child)
                        && title_color.0 != palette.ink_primary
                    {
                        title_color.0 = palette.ink_primary;
                    }
                }
            }
            Interaction::None => {
                if bg_color.0 != card_rest_bg {
                    bg_color.0 = card_rest_bg;
                }
                if *border_color != BorderColor::from(Color::NONE) {
                    *border_color = BorderColor::from(Color::NONE);
                }
                for child in children.iter() {
                    clear_child_badge_style(child, &mut params.badge_style_query);
                    if let Ok(mut title_color) = params.card_title_query.get_mut(child)
                        && title_color.0 != palette.ink_primary
                    {
                        title_color.0 = palette.ink_primary;
                    }
                }
            }
        }
    }
}

fn clear_child_badge_style(child: Entity, badge_style_query: &mut BadgeStyleQuery) {
    match badge_style_query.get_mut(child) {
        Ok((mut badge_bg, mut badge_border)) => {
            badge_bg.0 = Color::NONE;
            *badge_border = BorderColor::from(Color::NONE);
        }
        Err(err) => trace!("Preset card child {child:?} is not badge: {err}"),
    }
}

fn sync_category_chip_visuals(
    active_filter: PresetCategoryFilter,
    mode: crate::ui::theme::WorkspaceThemeMode,
    filter_btn_query: &mut FilterButtonQuery,
    text_color_query: &mut Query<&mut TextColor, Without<LibraryCardTitle>>,
) {
    let palette = mode.palette();
    let none_border = BorderColor::from(Color::NONE);
    let (active_bg, active_text, hover_bg) = if mode.is_dark() {
        (
            palette.chassis_keycap_active,
            palette.chassis_keycap_active_text,
            palette.chassis_keycap_hover,
        )
    } else {
        (CHIP_ACTIVE_BG, CHIP_ACTIVE_TEXT, CHIP_HOVER_BG)
    };
    for (interaction, filter_btn, mut bg_color, mut border_color, children) in filter_btn_query {
        let is_active = filter_btn.0 == active_filter;
        let is_hovered = *interaction == Interaction::Hovered;

        let target_bg = if is_active {
            active_bg
        } else if is_hovered {
            hover_bg
        } else {
            CHIP_REST_BG
        };
        if bg_color.0 != target_bg {
            bg_color.0 = target_bg;
        }
        if *border_color != none_border {
            *border_color = none_border;
        }

        let target_text = if is_active {
            active_text
        } else if is_hovered {
            palette.ink_primary
        } else {
            palette.ink_secondary
        };
        for child in children.iter() {
            if let Ok(mut text_color) = text_color_query.get_mut(child)
                && text_color.0 != target_text
            {
                text_color.0 = target_text;
            }
        }
    }
}

fn apply_preset_filter(
    params: &mut LibraryBrowserInteractionParams,
    active_filter: PresetCategoryFilter,
    search_query_lower: &str,
) {
    let mut matching_count = 0usize;
    #[cfg(feature = "std")]
    for (saved_item, mut node) in &mut params.saved_card_node_query {
        let show =
            super::saved_cards::saved_preset_matches(saved_item, active_filter, search_query_lower);
        let target_display = if show {
            matching_count += 1;
            Display::Flex
        } else {
            Display::None
        };
        if node.display != target_display {
            node.display = target_display;
        }
    }
    for (item, mut node) in &mut params.card_node_query {
        let cat_match = active_filter.matches(item.0);
        let search_match = search_query_lower.is_empty()
            || item
                .0
                .name()
                .to_ascii_lowercase()
                .contains(search_query_lower)
            || item
                .0
                .category()
                .to_ascii_lowercase()
                .contains(search_query_lower);
        let target_display = if cat_match && search_match {
            matching_count += 1;
            Display::Flex
        } else {
            Display::None
        };
        if node.display != target_display {
            node.display = target_display;
        }
    }
    #[cfg(feature = "std")]
    {
        let hint_display = if active_filter == PresetCategoryFilter::Saved && matching_count == 0 {
            Display::Flex
        } else {
            Display::None
        };
        for mut hint_node in &mut params.empty_saved_hint_q {
            if hint_node.display != hint_display {
                hint_node.display = hint_display;
            }
        }
    }

    let badge_label = if matching_count == 1 {
        "1 preset".to_string()
    } else {
        format!("{matching_count} presets")
    };
    for mut text in &mut params.count_badge_query {
        if **text != badge_label {
            text.0.clone_from(&badge_label);
        }
    }

    let base_h = presets_grid_content_height(matching_count);
    let inv_scale = 1.0
        / params
            .ui_scale
            .as_ref()
            .map_or(1.0, |s| s.0.clamp(MIN_MODAL_UI_SCALE, MAX_MODAL_UI_SCALE));
    for (mut scroll, mut scroll_base) in &mut params.scroll_query {
        scroll_base.0 = base_h;
        scroll.content_height = Some(base_h * inv_scale);
        scroll.scroll_offset = 0.0;
    }

    for mut grid_node in &mut params.grid_container_query {
        grid_node.top = Val::Px(0.0);
        grid_node.justify_content = JustifyContent::FlexStart;
    }
}
