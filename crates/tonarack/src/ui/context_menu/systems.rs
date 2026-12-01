use bevy::{
    ecs::system::SystemParam,
    input::{ButtonState, keyboard::Key},
    prelude::*,
};
use vut::{Button, Interaction};

use super::{
    spawn::{
        ACTION_BTN_BG_HOVER, ACTION_BTN_BG_REST, CLOSE_BTN_BG_HOVER, CLOSE_BTN_BG_REST,
        ContextMenuResources, DESTRUCTIVE_BTN_BG_HOVER, DESTRUCTIVE_BTN_BG_REST,
        MODULE_CARD_BG_HOVER, MODULE_CARD_BG_REST, matching_sorted_modules, spawn_context_menu,
    },
    state::{
        ContextMenu, ContextMenuAction, ContextMenuBackdrop, ContextMenuDialog, ContextMenuFab,
        ContextMenuItem, ContextMenuState, MenuContext,
    },
};
use crate::{
    core::module::ModuleRegistry,
    ui::{library::commands_despawn_recursive, theme::Theme},
};

const FAB_Z_INDEX: i32 = 100;
const FALLBACK_WINDOW_CENTER: Vec2 = Vec2::new(400.0, 300.0);
const FALLBACK_WORLD_POS: Vec2 = Vec2::new(240.0, 180.0);

/// Handles `Escape` (across all `MenuContext` variants), backdrop clicks, live search typing,
/// and `Enter` to spawn the first filtered module match.
pub fn handle_context_menu_input(
    mut state: ResMut<ContextMenuState>,
    backdrop_query: Query<&Interaction, (With<ContextMenuBackdrop>, Changed<Interaction>)>,
    dialog_query: Query<&Interaction, With<ContextMenuDialog>>,
    item_query: Query<&Interaction, With<ContextMenuItem>>,
    keyboard_input: Res<ButtonInput<KeyCode>>,
    mut char_input_events: Option<MessageReader<bevy::input::keyboard::KeyboardInput>>,
) {
    if !state.is_open {
        if state.submit_first_match {
            state.submit_first_match = false;
        }
        if let Some(ref mut events) = char_input_events {
            events.clear();
        }
        return;
    }

    if keyboard_input.just_pressed(KeyCode::Escape) {
        state.is_open = false;
        state.submit_first_match = false;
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
    ]);

    let mut enter_handled = false;
    if let Some(ref mut events) = char_input_events {
        for event in events.read() {
            if event.state != ButtonState::Pressed {
                continue;
            }
            if event.key_code == KeyCode::Escape || matches!(event.logical_key, Key::Escape) {
                state.is_open = false;
                state.submit_first_match = false;
                continue;
            }
            if !matches!(
                state.context,
                MenuContext::Global | MenuContext::ReplaceSelected { .. }
            ) {
                continue;
            }
            if event.key_code == KeyCode::Enter || matches!(event.logical_key, Key::Enter) {
                state.submit_first_match = true;
                enter_handled = true;
                continue;
            }
            if event.key_code == KeyCode::Backspace {
                state.search_query.pop();
                continue;
            }
            if !modifier_held {
                if let Key::Character(s) = &event.logical_key {
                    for c in s.chars() {
                        if !c.is_control() {
                            state.search_query.push(c);
                        }
                    }
                } else if matches!(event.logical_key, Key::Space)
                    || event.key_code == KeyCode::Space
                {
                    state.search_query.push(' ');
                }
            }
        }
    }

    if !enter_handled
        && state.is_open
        && matches!(
            state.context,
            MenuContext::Global | MenuContext::ReplaceSelected { .. }
        )
        && keyboard_input.just_pressed(KeyCode::Enter)
    {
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
            | ContextMenuAction::OpenReplaceForNode(_) => {
                if hovered {
                    act_hover
                } else {
                    act_rest
                }
            }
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
}

type GlobalMenuCountFilter = (
    With<super::global_menu::GlobalMenuMatchCountText>,
    Without<super::global_menu::GlobalMenuSearchInputText>,
);

type GlobalMenuSearchFilter = (
    With<super::global_menu::GlobalMenuSearchInputText>,
    Without<super::global_menu::GlobalMenuMatchCountText>,
);

type GlobalMenuSearchQuery<'w, 's> =
    Query<'w, 's, (&'static mut Text, &'static mut TextColor), GlobalMenuSearchFilter>;

#[derive(SystemParam)]
pub struct GlobalMenuInPlaceFilterQueries<'w, 's> {
    window_query: Query<'w, 's, &'static Window>,
    overlay_camera: Query<'w, 's, Entity, With<crate::ui::editor::OverlayCamera>>,
    cards: Query<
        'w,
        's,
        (
            &'static mut Node,
            &'static super::global_menu::GlobalMenuModuleCard,
        ),
    >,
    count_txt: Query<'w, 's, &'static mut Text, GlobalMenuCountFilter>,
    search_txt: GlobalMenuSearchQuery<'w, 's>,
    scroll_q: Query<'w, 's, &'static mut crate::ui::widgets::scroll_container::ScrollContainer>,
    snap: Local<'s, GlobalMenuFilterSnapshot>,
}

impl std::fmt::Debug for GlobalMenuInPlaceFilterQueries<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlobalMenuInPlaceFilterQueries")
            .finish_non_exhaustive()
    }
}

pub fn update_context_menu_ui(
    mut commands: Commands,
    state: Res<ContextMenuState>,
    menu_query: Query<Entity, With<ContextMenu>>,
    children_query: Query<&Children>,
    (registry, asset_server, ui_scale): (
        Res<ModuleRegistry>,
        Res<AssetServer>,
        Option<Res<UiScale>>,
    ),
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
        return;
    }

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
        if filter_q.snap.last_query != state.search_query {
            let matched: std::collections::HashSet<&str> =
                matching_sorted_modules(&registry, &state.search_query)
                    .into_iter()
                    .collect();
            let mut layout_dims = (3usize, 104.0f32, 1.0f32);
            for (mut node, card) in &mut filter_q.cards {
                layout_dims = (card.cols, card.card_height, card.inv_scale);
                let target_disp = if matched.contains(card.canonical_name.as_str()) {
                    Display::Flex
                } else {
                    Display::None
                };
                if node.display != target_disp {
                    node.display = target_disp;
                }
            }
            let count_str = format!("{} modules", matched.len());
            for mut txt in &mut filter_q.count_txt {
                if txt.0 != count_str {
                    txt.0.clone_from(&count_str);
                }
            }
            let (search_str, search_col) = if state.search_query.is_empty() {
                ("Search modules...", Theme::INK_MUTED)
            } else {
                (state.search_query.as_str(), Theme::INK_PRIMARY)
            };
            for (mut txt, mut col) in &mut filter_q.search_txt {
                if txt.0 != search_str {
                    txt.0 = search_str.to_string();
                }
                if col.0 != search_col {
                    col.0 = search_col;
                }
            }
            let new_content_h = super::global_menu::compute_module_grid_content_height(
                matched.len(),
                layout_dims.0,
                layout_dims.1,
                layout_dims.2,
            );
            for mut sc in &mut filter_q.scroll_q {
                sc.content_height = Some(new_content_h);
                sc.scroll_offset = 0.0;
            }
            filter_q.snap.last_query.clone_from(&state.search_query);
        }
        return;
    }

    if menu_query.is_empty() || state.is_changed() || ui_scale_changed {
        for entity in &menu_query {
            commands_despawn_recursive(entity, &mut commands, &children_query);
        }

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
            },
            overlay_cam,
            &filter_q.window_query,
        );
        filter_q.snap.spawned_all_cards = is_searchable_modal && state.search_query.is_empty();
        filter_q.snap.last_context = Some(state.context.clone());
        filter_q.snap.last_expanded = state.expanded_size;
        filter_q.snap.last_scale_bits = scale.to_bits();
        filter_q.snap.last_query.clone_from(&state.search_query);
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
        let first_match = matching_sorted_modules(&params.registry, &params.state.search_query)
            .first()
            .map(|name| (*name).to_string());
        if let Some(module_name) = first_match {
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

    for wire in wires_to_remove {
        if use_undo {
            let cmd = crate::ui::undo::RemoveConnectionCommand::new(
                wire.source_node,
                wire.source_pin,
                wire.target_node,
                wire.target_pin,
            );
            commands.queue(Box::new(move |world: &mut World| {
                world.resource_scope(|world, mut stack: Mut<crate::ui::undo::UndoStack>| {
                    stack.push(cmd, world);
                });
            }));
        } else {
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

pub fn setup_context_menu_fab(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    overlay_camera: Query<Entity, With<crate::ui::editor::OverlayCamera>>,
) {
    let Some(overlay_cam) = overlay_camera.iter().next() else {
        warn!("FAB spawned before OverlayCamera!");
        return;
    };
    let font = asset_server.load(Theme::font_main());

    commands
        .spawn((
            Button,
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(20.0),
                bottom: Val::Px(20.0),
                width: Val::Px(56.0),
                height: Val::Px(56.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(Val::Percent(50.0)),
                ..default()
            },
            BackgroundColor(Theme::ACCENT_PRIMARY),
            GlobalZIndex(FAB_Z_INDEX),
            ContextMenuFab,
            Visibility::Hidden,
            UiTargetCamera(overlay_cam),
            bevy::camera::visibility::RenderLayers::layer(1),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("+"),
                TextFont {
                    font: bevy::text::FontSource::Handle(font),
                    font_size: bevy::text::FontSize::Px(30.0),
                    ..default()
                },
                TextColor(Color::WHITE),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));
        });
}

type FabQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static GlobalTransform),
    (Changed<Interaction>, With<ContextMenuFab>),
>;

type GraphCameraQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Camera,
        &'static GlobalTransform,
        Option<&'static Projection>,
    ),
    (
        With<crate::ui::editor::GraphCamera>,
        Without<crate::ui::editor::GraphEditorWorld>,
    ),
>;

type GraphWorldTransformFilter = (
    With<crate::ui::editor::GraphEditorWorld>,
    Without<crate::ui::editor::GraphCamera>,
);

pub fn handle_fab_interaction(
    interaction_query: FabQuery,
    mut state: ResMut<ContextMenuState>,
    menu_query: Query<Entity, With<ContextMenu>>,
    mut commands: Commands,
    window_query: Query<&Window>,
    camera_query: GraphCameraQuery,
    world_query: Query<&GlobalTransform, GraphWorldTransformFilter>,
) {
    for (interaction, _) in interaction_query {
        if *interaction != Interaction::Pressed {
            continue;
        }
        if state.is_open {
            state.is_open = false;
            state.submit_first_match = false;
            for entity in &menu_query {
                commands.entity(entity).try_despawn();
            }
            continue;
        }

        state.is_open = true;
        state.submit_first_match = false;
        state.position = window_query
            .iter()
            .next()
            .map_or(FALLBACK_WINDOW_CENTER, |window| {
                Vec2::new(window.width() * 0.5, window.height() * 0.5)
            });

        let mut world_pos = FALLBACK_WORLD_POS;
        if let Some((camera, camera_gt, proj)) = camera_query.iter().next()
            && let Ok(wp) = camera.viewport_to_world_2d(camera_gt, state.position)
        {
            let flip_y = matches!(
                proj,
                Some(Projection::Orthographic(ortho)) if ortho.viewport_origin.y >= 0.99
            );
            if let Some(world_gt) = world_query.iter().next() {
                let inverse = world_gt.to_matrix().inverse();
                let local = inverse
                    .transform_point3(Vec3::new(wp.x, wp.y, 0.0))
                    .truncate();
                world_pos = if flip_y {
                    Vec2::new(local.x, -local.y)
                } else {
                    local
                };
            } else {
                world_pos = if flip_y { Vec2::new(wp.x, -wp.y) } else { wp };
            }
        }

        state.world_position = world_pos;
        state.context = MenuContext::Global;
        state.search_query.clear();
    }
}
