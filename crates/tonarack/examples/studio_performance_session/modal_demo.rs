use bevy::prelude::*;
use tonarack::ui::{
    editor::OverlayCamera,
    library::Preset,
    library_browser::{
        CloseLibraryButton, LibraryBrowserModal, LibraryCategoryFilterButton,
        LibraryPresetCountBadge, LibraryPresetItem, LibraryPresetsGridContainer,
        LibraryPresetsScrollArea, LibrarySearchClearButton, LibrarySearchInput, LibrarySearchQuery,
        LibrarySearchText, PresetCategoryFilter, spawn_library_browser_modal,
    },
    widgets::scroll_container::ScrollContainer,
};

use super::SessionState;

type ModalCloseButtonQueryData = (
    &'static mut BackgroundColor,
    &'static mut BorderColor,
    &'static Children,
);
type ModalCloseButtonQueryFilter = (
    With<CloseLibraryButton>,
    Without<LibraryCategoryFilterButton>,
    Without<LibraryPresetItem>,
    Without<LibrarySearchInput>,
    Without<LibrarySearchClearButton>,
);
type ModalCloseButtonQuery<'w, 's> =
    Query<'w, 's, ModalCloseButtonQueryData, ModalCloseButtonQueryFilter>;

type ModalFilterButtonQueryData = (
    &'static LibraryCategoryFilterButton,
    &'static mut BackgroundColor,
    &'static mut BorderColor,
);
type ModalFilterButtonQueryFilter = (
    With<LibraryCategoryFilterButton>,
    Without<CloseLibraryButton>,
    Without<LibraryPresetItem>,
    Without<LibrarySearchInput>,
    Without<LibrarySearchClearButton>,
);
type ModalFilterButtonQuery<'w, 's> =
    Query<'w, 's, ModalFilterButtonQueryData, ModalFilterButtonQueryFilter>;

type ModalItemQueryData = (
    &'static LibraryPresetItem,
    &'static mut BackgroundColor,
    &'static mut BorderColor,
    &'static Children,
);
type ModalItemQueryFilter = (
    With<LibraryPresetItem>,
    Without<CloseLibraryButton>,
    Without<LibraryCategoryFilterButton>,
    Without<LibrarySearchInput>,
    Without<LibrarySearchClearButton>,
);
type ModalItemQuery<'w, 's> = Query<'w, 's, ModalItemQueryData, ModalItemQueryFilter>;

type ModalScrollQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut ScrollContainer, &'static Children),
    With<LibraryPresetsScrollArea>,
>;

type ModalGridNodeQueryData = (&'static mut Node, Option<&'static ComputedNode>);
type ModalGridNodeQueryFilter = (
    With<LibraryPresetsGridContainer>,
    Without<LibraryPresetItem>,
    Without<LibrarySearchClearButton>,
);
type ModalGridNodeQuery<'w, 's> = Query<'w, 's, ModalGridNodeQueryData, ModalGridNodeQueryFilter>;

type ModalCardNodeQueryData = (&'static LibraryPresetItem, &'static mut Node);
type ModalCardNodeQueryFilter = (
    With<LibraryPresetItem>,
    Without<LibraryPresetsGridContainer>,
    Without<LibrarySearchClearButton>,
);
type ModalCardNodeQuery<'w, 's> = Query<'w, 's, ModalCardNodeQueryData, ModalCardNodeQueryFilter>;

type ModalCountBadgeQuery<'w, 's> =
    Query<'w, 's, &'static mut Text, (With<LibraryPresetCountBadge>, Without<LibrarySearchText>)>;

type ModalSearchInputQueryData = (&'static mut BorderColor, &'static mut BackgroundColor);
type ModalSearchInputQueryFilter = (
    With<LibrarySearchInput>,
    Without<CloseLibraryButton>,
    Without<LibraryCategoryFilterButton>,
    Without<LibraryPresetItem>,
    Without<LibrarySearchClearButton>,
);
type ModalSearchInputQuery<'w, 's> =
    Query<'w, 's, ModalSearchInputQueryData, ModalSearchInputQueryFilter>;

type ModalSearchTextQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Text, &'static mut TextColor),
    (With<LibrarySearchText>, Without<LibraryPresetCountBadge>),
>;

type ModalClearButtonQueryData = (
    &'static mut Node,
    &'static mut BackgroundColor,
    &'static mut BorderColor,
    &'static Children,
);
type ModalClearButtonQueryFilter = (
    With<LibrarySearchClearButton>,
    Without<CloseLibraryButton>,
    Without<LibraryCategoryFilterButton>,
    Without<LibraryPresetItem>,
    Without<LibrarySearchInput>,
    Without<LibraryPresetsGridContainer>,
);
type ModalClearButtonQuery<'w, 's> =
    Query<'w, 's, ModalClearButtonQueryData, ModalClearButtonQueryFilter>;

#[derive(bevy::ecs::system::SystemParam)]
pub struct ModalScheduleQueries<'w, 's> {
    scroll: ModalScrollQuery<'w, 's>,
    node: ModalGridNodeQuery<'w, 's>,
    item: ModalItemQuery<'w, 's>,
    close_btn: ModalCloseButtonQuery<'w, 's>,
    filter_btn: ModalFilterButtonQuery<'w, 's>,
    card_nodes: ModalCardNodeQuery<'w, 's>,
    count_badge: ModalCountBadgeQuery<'w, 's>,
    search_input: ModalSearchInputQuery<'w, 's>,
    search_text: ModalSearchTextQuery<'w, 's>,
    clear_btn: ModalClearButtonQuery<'w, 's>,
    text_color: Query<'w, 's, &'static mut TextColor, Without<LibrarySearchText>>,
}

pub fn run_studio_modal_session(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    session: Res<SessionState>,
    overlay_cam_query: Query<Entity, With<OverlayCamera>>,
    mut modal_query: Query<(Entity, &mut LibrarySearchQuery), With<LibraryBrowserModal>>,
    mut queries: ModalScheduleQueries,
) {
    let frame = session.frame;
    handle_modal_schedule(
        &mut commands,
        &asset_server,
        frame,
        &overlay_cam_query,
        &mut modal_query,
        &mut queries,
    );
}

fn handle_modal_schedule(
    commands: &mut Commands,
    asset_server: &AssetServer,
    frame: u32,
    overlay_cam_query: &Query<Entity, With<OverlayCamera>>,
    modal_query: &mut Query<(Entity, &mut LibrarySearchQuery), With<LibraryBrowserModal>>,
    queries: &mut ModalScheduleQueries,
) {
    if frame == 820 {
        if let Some(overlay_cam) = overlay_cam_query.iter().next() {
            info!("Session: Opening Library Browser modal for visual review");
            spawn_library_browser_modal(commands, asset_server, overlay_cam);
        }
    } else if (825..830).contains(&frame) {
        for (filter_btn, mut bg, mut border) in queries.filter_btn.iter_mut() {
            if filter_btn.0 == PresetCategoryFilter::Modular {
                *bg = BackgroundColor(filter_btn.0.accent_color().with_alpha(0.20));
                *border = BorderColor::from(filter_btn.0.accent_color().with_alpha(0.60));
            } else if filter_btn.0 == PresetCategoryFilter::All {
                *bg = BackgroundColor(filter_btn.0.accent_color());
                *border = BorderColor::from(Color::WHITE);
            } else {
                *bg = BackgroundColor(tonarack::ui::theme::Theme::HEADER_NODE);
                *border = BorderColor::from(filter_btn.0.accent_color().with_alpha(0.35));
            }
        }
    } else if (830..845).contains(&frame) {
        let active_demo_filter = if frame < 838 {
            PresetCategoryFilter::Modular
        } else {
            PresetCategoryFilter::Synth
        };

        for (filter_btn, mut bg, mut border) in queries.filter_btn.iter_mut() {
            if filter_btn.0 == active_demo_filter {
                *bg = BackgroundColor(filter_btn.0.accent_color());
                *border = BorderColor::from(Color::WHITE);
            } else {
                *bg = BackgroundColor(tonarack::ui::theme::Theme::HEADER_NODE);
                *border = BorderColor::from(filter_btn.0.accent_color().with_alpha(0.35));
            }
        }

        let mut match_count = 0usize;
        for (item, mut node) in queries.card_nodes.iter_mut() {
            if active_demo_filter.matches(item.0) {
                match_count += 1;
                node.display = Display::Flex;
            } else {
                node.display = Display::None;
            }
        }

        for mut badge_text in queries.count_badge.iter_mut() {
            **badge_text = format!("{match_count} presets");
        }
    } else if (846..875).contains(&frame) {
        for (mut border, mut bg) in queries.search_input.iter_mut() {
            *border = BorderColor::from(tonarack::ui::theme::Theme::ACCENT_PRIMARY);
            *bg = BackgroundColor(Color::srgb(0.12, 0.12, 0.16));
        }

        let is_cleared_by_button = frame >= 872;
        let is_clear_hovered = (867..872).contains(&frame);

        let query_str = if is_cleared_by_button {
            ""
        } else if frame < 852 {
            "b"
        } else if frame < 858 {
            "ba"
        } else {
            "bass"
        };

        for (_, mut modal_query_comp) in modal_query.iter_mut() {
            if modal_query_comp.0 != query_str {
                modal_query_comp.0 = query_str.to_string();
            }
        }

        for (mut clear_node, mut clear_bg, mut clear_border, children) in
            queries.clear_btn.iter_mut()
        {
            if is_cleared_by_button {
                clear_node.display = Display::None;
            } else {
                clear_node.display = Display::Flex;
                if is_clear_hovered {
                    *clear_bg = BackgroundColor(Color::srgb(0.24, 0.24, 0.30));
                    *clear_border = BorderColor::from(tonarack::ui::theme::Theme::ACCENT_PRIMARY);
                    for child in children.iter() {
                        if let Ok(mut text_color) = queries.text_color.get_mut(child) {
                            *text_color = TextColor(Color::WHITE);
                        }
                    }
                } else {
                    *clear_bg = BackgroundColor(tonarack::ui::theme::Theme::HEADER_NODE);
                    *clear_border = BorderColor::from(tonarack::ui::theme::Theme::BORDER_NODE);
                    for child in children.iter() {
                        if let Ok(mut text_color) = queries.text_color.get_mut(child) {
                            *text_color = TextColor(tonarack::ui::theme::Theme::TEXT_SECONDARY);
                        }
                    }
                }
            }
        }

        for (mut text, mut text_color) in queries.search_text.iter_mut() {
            if query_str.is_empty() {
                **text = "Search presets...".to_string();
                *text_color = TextColor(tonarack::ui::theme::Theme::TEXT_SECONDARY);
            } else {
                **text = query_str.to_string();
                *text_color = TextColor(Color::WHITE);
            }
        }

        let mut match_count = 0usize;
        for (item, mut node) in queries.card_nodes.iter_mut() {
            let matches_query = query_str.is_empty()
                || item.0.name().to_lowercase().contains(query_str)
                || item.0.category().to_lowercase().contains(query_str);
            if matches_query {
                match_count += 1;
                node.display = Display::Flex;
            } else {
                node.display = Display::None;
            }
        }

        for mut badge_text in queries.count_badge.iter_mut() {
            **badge_text = format!("{match_count} presets");
        }
    } else if frame == 876 {
        for (_, mut modal_query_comp) in modal_query.iter_mut() {
            modal_query_comp.0.clear();
        }
        for (mut border, mut bg) in queries.search_input.iter_mut() {
            *border = BorderColor::from(tonarack::ui::theme::Theme::BORDER_NODE);
            *bg = BackgroundColor(tonarack::ui::theme::Theme::BACKGROUND_DARK);
        }
        for (mut clear_node, _, _, _) in queries.clear_btn.iter_mut() {
            clear_node.display = Display::None;
        }
        for (mut text, mut text_color) in queries.search_text.iter_mut() {
            **text = "Search presets...".to_string();
            *text_color = TextColor(tonarack::ui::theme::Theme::TEXT_SECONDARY);
        }
        for (filter_btn, mut bg, mut border) in queries.filter_btn.iter_mut() {
            if filter_btn.0 == PresetCategoryFilter::All {
                *bg = BackgroundColor(filter_btn.0.accent_color());
                *border = BorderColor::from(Color::WHITE);
            } else {
                *bg = BackgroundColor(tonarack::ui::theme::Theme::HEADER_NODE);
                *border = BorderColor::from(filter_btn.0.accent_color().with_alpha(0.35));
            }
        }
        for (_, mut node) in queries.card_nodes.iter_mut() {
            node.display = Display::Flex;
        }
        for mut badge_text in queries.count_badge.iter_mut() {
            **badge_text = format!("{} presets", Preset::ALL_PRESETS.len());
        }
        for (mut scroll, children) in queries.scroll.iter_mut() {
            scroll.scroll_offset = 0.0;
            if let Some(&first_child) = children.first()
                && let Ok((mut node, _)) = queries.node.get_mut(first_child)
            {
                node.top = Val::Px(0.0);
            }
        }
    } else if (880..915).contains(&frame) {
        let scroll_progress = (frame - 880) as f32 / 35.0;
        let target_offset = -scroll_progress * 480.0;
        for (mut scroll, children) in queries.scroll.iter_mut() {
            scroll.scroll_offset = target_offset;
            if let Some(&first_child) = children.first()
                && let Ok((mut node, _)) = queries.node.get_mut(first_child)
            {
                node.top = Val::Px(target_offset);
            }
        }

        let hovered_preset = if frame < 892 {
            Preset::DroneScape
        } else if frame < 904 {
            Preset::LeadScreamer
        } else {
            Preset::CyberpunkBass
        };

        for (item, mut bg, mut border, children) in queries.item.iter_mut() {
            let is_hovered = item.0 == hovered_preset;
            if is_hovered {
                *bg = BackgroundColor(Color::srgb(0.18, 0.18, 0.22));
                *border = BorderColor::from(tonarack::ui::theme::Theme::ACCENT_PRIMARY);
                for child in children.iter() {
                    if let Ok(mut text_color) = queries.text_color.get_mut(child) {
                        *text_color = TextColor(Color::WHITE);
                    }
                }
            } else {
                *bg = BackgroundColor(tonarack::ui::theme::Theme::BACKGROUND_DARK);
                *border = BorderColor::from(tonarack::ui::theme::Theme::BORDER_NODE);
                for child in children.iter() {
                    if let Ok(mut text_color) = queries.text_color.get_mut(child) {
                        *text_color = TextColor(tonarack::ui::theme::Theme::TEXT_PRIMARY);
                    }
                }
            }
        }
    } else if (916..938).contains(&frame) {
        let return_progress = (frame - 916) as f32 / 22.0;
        let target_offset = -(1.0 - return_progress) * 480.0;
        for (mut scroll, children) in queries.scroll.iter_mut() {
            scroll.scroll_offset = target_offset;
            if let Some(&first_child) = children.first()
                && let Ok((mut node, _)) = queries.node.get_mut(first_child)
            {
                node.top = Val::Px(target_offset);
            }
        }

        let hovered_preset = if frame < 927 {
            Preset::GlitchGarden
        } else {
            Preset::EurorackVibes
        };

        for (item, mut bg, mut border, children) in queries.item.iter_mut() {
            let is_hovered = item.0 == hovered_preset;
            if is_hovered {
                *bg = BackgroundColor(Color::srgb(0.18, 0.18, 0.22));
                *border = BorderColor::from(tonarack::ui::theme::Theme::ACCENT_PRIMARY);
                for child in children.iter() {
                    if let Ok(mut text_color) = queries.text_color.get_mut(child) {
                        *text_color = TextColor(Color::WHITE);
                    }
                }
            } else {
                *bg = BackgroundColor(tonarack::ui::theme::Theme::BACKGROUND_DARK);
                *border = BorderColor::from(tonarack::ui::theme::Theme::BORDER_NODE);
                for child in children.iter() {
                    if let Ok(mut text_color) = queries.text_color.get_mut(child) {
                        *text_color = TextColor(tonarack::ui::theme::Theme::TEXT_PRIMARY);
                    }
                }
            }
        }
    } else if (938..948).contains(&frame) {
        for (mut bg, mut border, children) in queries.close_btn.iter_mut() {
            *bg = BackgroundColor(tonarack::ui::theme::Theme::ACCENT_ERROR);
            *border = BorderColor::from(Color::WHITE);
            for child in children.iter() {
                if let Ok(mut text_color) = queries.text_color.get_mut(child) {
                    *text_color = TextColor(Color::WHITE);
                }
            }
        }
    } else if frame == 948 {
        for (modal_entity, _) in modal_query.iter() {
            info!("Session: Closing Library Browser modal");
            commands.entity(modal_entity).try_despawn();
        }
    }
}
