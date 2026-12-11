//! Live marquee rectangle overlay and zoom-invariant floating multi-node action bar.

use bevy::prelude::*;
use uuid::Uuid;
use vut::{Button, Interaction};

use super::commands::{
    execute_group_selected_nodes, execute_remove_selected_nodes, execute_ungroup_selected_nodes,
    open_replace_selected_modal,
};
use crate::{
    audio::graph::NodeId,
    core::state::TonaRackState,
    ui::{
        interaction::{InteractionMode, InteractionState},
        theme::{CanvasToolMode, Theme, WorkspaceThemeMode},
        widgets::{Selected, keyboard::VirtualKeyboardRoot, node::NodeViewport},
    },
};

const MARQUEE_Z_INDEX: i32 = 190;
const MARQUEE_BORDER_PX: f32 = 1.5;
const MARQUEE_RADIUS_PX: f32 = 3.0;
const MARQUEE_FILL: Color = Color::srgba(1.0, 0.31, 0.0, 0.10);
const MARQUEE_STROKE: Color = Color::srgba(1.0, 0.31, 0.0, 0.88);

const ACTION_BAR_Z_INDEX: i32 = 210;
const ACTION_BAR_BOTTOM_PX: f32 = 16.0;
const ACTION_BAR_KB_GAP_PX: f32 = 22.0;
const ACTION_BAR_ABOVE_KB_PX: f32 = 224.0;
const ACTION_BAR_PAD_X_PX: f32 = 10.0;
const ACTION_BAR_PAD_Y_PX: f32 = 6.0;
const ACTION_BAR_GAP_PX: f32 = 6.0;
const ACTION_BAR_RADIUS_PX: f32 = 6.0;
const ACTION_BAR_BORDER_PX: f32 = 1.5;
const ACTION_BTN_PAD_X_PX: f32 = 8.0;
const ACTION_BTN_PAD_Y_PX: f32 = 5.0;
const ACTION_BTN_ICON_PX: f32 = 12.0;
const ACTION_BTN_GAP_PX: f32 = 5.0;
const ACTION_BTN_RADIUS_PX: f32 = 4.5;
const ACTION_FONT_PX: f32 = 12.0;
const COUNT_FONT_PX: f32 = 12.0;
const MIN_HUD_SCALE: f32 = 0.20;
const MAX_HUD_SCALE: f32 = 5.0;
const DEFAULT_VIEWPORT_W_PX: f32 = 1600.0;
const ACTION_BAR_EST_WIDTH_PX: f32 = 340.0;
const DESTRUCTIVE_TEXT_COLOR_LIGHT: Color = Theme::ACCENT_ERROR;
const DESTRUCTIVE_TEXT_COLOR_DARK: Color = Color::srgb(0.98, 0.45, 0.42);

/// Screen-space marquee rectangle shown while dragging a multi-node box selection.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SelectionMarqueeOverlay;

/// Root of the floating bottom-center selection toolbar (`Group` / `Ungroup` / `Replace` / `Remove`).
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SelectionActionBar;

/// Monospaced `"{N} selected"` label inside [`SelectionActionBar`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SelectionCountText;

/// Baseline `Node` metrics for inverse-`UiScale` HUD sizing of [`SelectionActionBar`] children.
#[derive(Component, Debug, Clone)]
pub struct SelectionBarBaseNode(pub Node);

/// Baseline font size for inverse-`UiScale` HUD sizing of [`SelectionActionBar`] text.
#[derive(Component, Debug, Clone, Copy)]
pub struct SelectionBarBaseFont(pub f32);

/// Action button inside [`SelectionActionBar`].
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionBarAction {
    Group,
    Ungroup,
    Replace,
    Remove,
    Clear,
}

fn bar_node(node: Node) -> (Node, SelectionBarBaseNode) {
    let base = SelectionBarBaseNode(node.clone());
    (node, base)
}

fn spawn_action_pill(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    icon: crate::ui::widgets::svg_icons::SvgIconKind,
    label: &str,
    action: SelectionBarAction,
    text_color: Color,
) {
    parent
        .spawn((
            Button,
            action,
            bar_node(Node {
                padding: UiRect::axes(Val::Px(ACTION_BTN_PAD_X_PX), Val::Px(ACTION_BTN_PAD_Y_PX)),
                column_gap: Val::Px(ACTION_BTN_GAP_PX),
                border_radius: BorderRadius::all(Val::Px(ACTION_BTN_RADIUS_PX)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            }),
            BackgroundColor(Theme::CHASSIS_KEYCAP),
            Interaction::None,
            bevy::camera::visibility::RenderLayers::layer(1),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|btn| {
            let icon_ent = crate::ui::widgets::svg_icons::spawn_svg_icon(
                btn,
                icon,
                ACTION_BTN_ICON_PX,
                text_color,
            );
            let mut cmds = btn.commands();
            let mut icon_cmd = cmds.entity(icon_ent);
            icon_cmd.insert((
                SelectionBarBaseNode(Node {
                    width: Val::Px(ACTION_BTN_ICON_PX),
                    height: Val::Px(ACTION_BTN_ICON_PX),
                    flex_shrink: 0.0,
                    ..default()
                }),
                bevy::camera::visibility::RenderLayers::layer(1),
            ));
            if action == SelectionBarAction::Remove {
                icon_cmd.insert(crate::ui::theme::FixedThemeSurface);
            }
            btn.spawn((
                Text::new(label),
                TextFont {
                    font: bevy::text::FontSource::Handle(font.clone()),
                    font_size: bevy::text::FontSize::Px(ACTION_FONT_PX),
                    ..default()
                },
                SelectionBarBaseFont(ACTION_FONT_PX),
                TextLayout::no_wrap(),
                TextColor(text_color),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                bevy::camera::visibility::RenderLayers::layer(1),
            ));
        });
}

/// Spawns the hidden [`SelectionMarqueeOverlay`] and [`SelectionActionBar`] HUD elements.
pub fn setup_selection_overlays(mut commands: Commands, asset_server: Res<AssetServer>) {
    let main_font = asset_server.load(Theme::font_main());
    let mono_font = asset_server.load(Theme::font_mono());

    commands.spawn((
        SelectionMarqueeOverlay,
        Node {
            position_type: PositionType::Absolute,
            display: Display::None,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Px(0.0),
            height: Val::Px(0.0),
            border: UiRect::all(Val::Px(MARQUEE_BORDER_PX)),
            border_radius: BorderRadius::all(Val::Px(MARQUEE_RADIUS_PX)),
            ..default()
        },
        BackgroundColor(MARQUEE_FILL),
        BorderColor::from(MARQUEE_STROKE),
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
        bevy::camera::visibility::RenderLayers::layer(1),
        GlobalZIndex(MARQUEE_Z_INDEX),
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ));

    commands
        .spawn((
            SelectionActionBar,
            bar_node(Node {
                position_type: PositionType::Absolute,
                display: Display::None,
                bottom: Val::Px(ACTION_BAR_BOTTOM_PX),
                left: Val::Px(0.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(ACTION_BAR_GAP_PX),
                padding: UiRect::axes(Val::Px(ACTION_BAR_PAD_X_PX), Val::Px(ACTION_BAR_PAD_Y_PX)),
                border: UiRect::all(Val::Px(ACTION_BAR_BORDER_PX)),
                border_radius: BorderRadius::all(Val::Px(ACTION_BAR_RADIUS_PX)),
                ..default()
            }),
            BackgroundColor(Theme::LIGHT_TOP_BAR_BG),
            BorderColor::from(Theme::CHASSIS_BORDER),
            bevy::camera::visibility::RenderLayers::layer(1),
            GlobalZIndex(ACTION_BAR_Z_INDEX),
            bevy::ui::FocusPolicy::Block,
            Interaction::None,
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|bar| {
            let sel_icon = crate::ui::widgets::svg_icons::spawn_svg_icon(
                bar,
                crate::ui::widgets::svg_icons::SvgIconKind::SelectBox,
                ACTION_BTN_ICON_PX,
                Theme::INK_SECONDARY,
            );
            bar.commands().entity(sel_icon).insert((
                SelectionBarBaseNode(Node {
                    width: Val::Px(ACTION_BTN_ICON_PX),
                    height: Val::Px(ACTION_BTN_ICON_PX),
                    flex_shrink: 0.0,
                    ..default()
                }),
                bevy::camera::visibility::RenderLayers::layer(1),
            ));
            bar.spawn((
                SelectionCountText,
                Text::new("0"),
                TextFont {
                    font: bevy::text::FontSource::Handle(mono_font),
                    font_size: bevy::text::FontSize::Px(COUNT_FONT_PX),
                    ..default()
                },
                SelectionBarBaseFont(COUNT_FONT_PX),
                TextLayout::no_wrap(),
                TextColor(Theme::INK_SECONDARY),
                bar_node(Node {
                    margin: UiRect::right(Val::Px(4.0)),
                    ..default()
                }),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                bevy::camera::visibility::RenderLayers::layer(1),
            ));
            spawn_action_pill(
                bar,
                &main_font,
                crate::ui::widgets::svg_icons::SvgIconKind::GroupCluster,
                "Group",
                SelectionBarAction::Group,
                Theme::INK_PRIMARY,
            );
            spawn_action_pill(
                bar,
                &main_font,
                crate::ui::widgets::svg_icons::SvgIconKind::UngroupCluster,
                "Ungroup",
                SelectionBarAction::Ungroup,
                Theme::INK_PRIMARY,
            );
            spawn_action_pill(
                bar,
                &main_font,
                crate::ui::widgets::svg_icons::SvgIconKind::SwapReplace,
                "Replace",
                SelectionBarAction::Replace,
                Theme::INK_PRIMARY,
            );
            spawn_action_pill(
                bar,
                &main_font,
                crate::ui::widgets::svg_icons::SvgIconKind::TrashDelete,
                "Delete",
                SelectionBarAction::Remove,
                DESTRUCTIVE_TEXT_COLOR_LIGHT,
            );
            bar.spawn((
                Button,
                SelectionBarAction::Clear,
                bar_node(Node {
                    width: Val::Px(24.0),
                    height: Val::Px(24.0),
                    border_radius: BorderRadius::all(Val::Px(ACTION_BTN_RADIUS_PX)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                }),
                BackgroundColor(Color::NONE),
                Interaction::None,
                bevy::camera::visibility::RenderLayers::layer(1),
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .with_children(|btn| {
                let icon_ent = crate::ui::widgets::svg_icons::spawn_svg_icon(
                    btn,
                    crate::ui::widgets::svg_icons::SvgIconKind::CloseX,
                    11.0,
                    Theme::INK_SECONDARY,
                );
                btn.commands().entity(icon_ent).insert((
                    SelectionBarBaseNode(Node {
                        width: Val::Px(11.0),
                        height: Val::Px(11.0),
                        flex_shrink: 0.0,
                        ..default()
                    }),
                    bevy::camera::visibility::RenderLayers::layer(1),
                ));
            });
        });
}

const fn scale_px(val: Val, s: f32) -> Val {
    match val {
        Val::Px(v) => Val::Px(v * s),
        other => other,
    }
}

const fn scale_rect(r: UiRect, s: f32) -> UiRect {
    UiRect {
        left: scale_px(r.left, s),
        right: scale_px(r.right, s),
        top: scale_px(r.top, s),
        bottom: scale_px(r.bottom, s),
    }
}

/// Updates the screen-space [`SelectionMarqueeOverlay`] rectangle during box-select drags.
pub fn sync_marquee_overlay(
    interaction_state: Option<Res<InteractionState>>,
    ui_scale: Option<Res<UiScale>>,
    mut marquee_q: Query<&mut Node, With<SelectionMarqueeOverlay>>,
) {
    let inv = 1.0 / ui_scale.map_or(1.0, |s| s.0.clamp(MIN_HUD_SCALE, MAX_HUD_SCALE));
    let active_rect = interaction_state.as_deref().and_then(|is| match is.mode {
        InteractionMode::BoxSelecting { start_screen, .. } => {
            Some(Rect::from_corners(start_screen, is.cursor_pos))
        }
        _ => None,
    });

    for mut node in &mut marquee_q {
        if let Some(rect) = active_rect {
            node.display = Display::Flex;
            node.left = Val::Px(rect.min.x * inv);
            node.top = Val::Px(rect.min.y * inv);
            node.width = Val::Px(rect.width() * inv);
            node.height = Val::Px(rect.height() * inv);
            node.border = UiRect::all(Val::Px(MARQUEE_BORDER_PX * inv));
            node.border_radius = BorderRadius::all(Val::Px(MARQUEE_RADIUS_PX * inv));
        } else if node.display != Display::None {
            node.display = Display::None;
        }
    }
}

type ActionBarBtnQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static SelectionBarAction,
        &'static Interaction,
        &'static mut Node,
        &'static SelectionBarBaseNode,
        &'static mut BackgroundColor,
        Option<&'static Children>,
    ),
    Without<SelectionActionBar>,
>;

type ActionBarIconNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        &'static SelectionBarBaseNode,
        Option<&'static mut crate::ui::widgets::svg_icons::SvgIcon>,
    ),
    (Without<SelectionActionBar>, Without<SelectionBarAction>),
>;

type ActionBarHudContext<'w> = (
    Option<Res<'w, CanvasToolMode>>,
    Option<Res<'w, WorkspaceThemeMode>>,
    Option<Res<'w, TonaRackState>>,
    Option<Res<'w, UiScale>>,
    Option<Res<'w, crate::ui::widgets::keyboard::KeyboardSizingState>>,
);

type ActionBarViewportQueries<'w, 's> = (
    Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
    Query<'w, 's, &'static Visibility, With<VirtualKeyboardRoot>>,
);

type ActionBarTextQueries<'w, 's> = (
    Query<'w, 's, &'static mut Text, With<SelectionCountText>>,
    Query<'w, 's, (&'static mut TextFont, &'static SelectionBarBaseFont)>,
    Query<'w, 's, &'static mut TextColor, Without<SelectionCountText>>,
);

/// Syncs visibility, button availability, hover tints, and inverse-`UiScale` geometry of [`SelectionActionBar`].
pub fn sync_selection_action_bar(
    (tool_mode, theme_mode, state, ui_scale, kb_sizing): ActionBarHudContext,
    selected_q: Query<&NodeId, (With<Selected>, With<NodeViewport>)>,
    (window_q, kb_q): ActionBarViewportQueries,
    mut bar_q: Query<(&mut Node, &SelectionBarBaseNode), With<SelectionActionBar>>,
    (mut btns_q, mut icon_nodes_q): (ActionBarBtnQuery, ActionBarIconNodeQuery),
    (mut count_q, mut fonts_q, mut text_col_q): ActionBarTextQueries,
) {
    let box_tool = CanvasToolMode::resolve(tool_mode.as_deref()).is_box_select();
    let mode = WorkspaceThemeMode::resolve(theme_mode.as_deref());
    let palette = mode.palette();

    let mut sel_count = 0usize;
    let mut any_grouped = false;
    let mut first_group: Option<Uuid> = None;
    let mut all_same_group = true;
    for nid in &selected_q {
        sel_count += 1;
        let gid = state
            .as_deref()
            .and_then(|s| s.nodes.get(&nid.0))
            .and_then(|nd| nd.group_id);
        if let Some(g) = gid {
            any_grouped = true;
            match first_group {
                None => first_group = Some(g),
                Some(prev) if prev != g => all_same_group = false,
                Some(_) => {}
            }
        } else {
            all_same_group = false;
        }
    }

    let show_bar = sel_count >= 2 || any_grouped || (box_tool && sel_count >= 1);
    let clamped = ui_scale.map_or(1.0, |s| s.0.clamp(MIN_HUD_SCALE, MAX_HUD_SCALE));
    let viewport_w = window_q
        .iter()
        .next()
        .map_or(DEFAULT_VIEWPORT_W_PX, Window::width);
    let mobile_fit = ((viewport_w - 16.0) / ACTION_BAR_EST_WIDTH_PX).clamp(0.68, 1.0);
    let eff = mobile_fit / clamped;
    let kb_open = kb_q.iter().any(|v| *v == Visibility::Visible);
    let bottom_px = if kb_open {
        kb_sizing
            .as_deref()
            .map_or(ACTION_BAR_ABOVE_KB_PX * mobile_fit, |sz| {
                sz.current_height_px + ACTION_BAR_KB_GAP_PX
            })
    } else {
        ACTION_BAR_BOTTOM_PX
    };

    for (mut node, base) in &mut bar_q {
        if !show_bar {
            if node.display != Display::None {
                node.display = Display::None;
            }
            continue;
        }
        let est_w = ACTION_BAR_EST_WIDTH_PX * mobile_fit;
        node.display = Display::Flex;
        node.bottom = Val::Px(bottom_px / clamped);
        node.left = Val::Px(((viewport_w - est_w).max(8.0) * 0.5) / clamped);
        node.column_gap = scale_px(base.0.column_gap, eff);
        node.padding = scale_rect(base.0.padding, eff);
        node.border = scale_rect(base.0.border, eff);
        node.border_radius = BorderRadius::all(Val::Px(ACTION_BAR_RADIUS_PX * eff));
    }
    if !show_bar {
        return;
    }

    let label = format!("{sel_count}");
    for mut txt in &mut count_q {
        if txt.0 != label {
            txt.0.clone_from(&label);
        }
    }

    let show_group = sel_count >= 2 && !(any_grouped && all_same_group);
    let show_ungroup = any_grouped;
    let remove_text_col = if mode.is_dark() {
        DESTRUCTIVE_TEXT_COLOR_DARK
    } else {
        DESTRUCTIVE_TEXT_COLOR_LIGHT
    };

    for (action, inter, mut node, base, mut bg, children_opt) in &mut btns_q {
        let visible = match *action {
            SelectionBarAction::Group => show_group,
            SelectionBarAction::Ungroup => show_ungroup,
            SelectionBarAction::Replace
            | SelectionBarAction::Remove
            | SelectionBarAction::Clear => true,
        };
        node.display = if visible {
            Display::Flex
        } else {
            Display::None
        };
        if !visible {
            continue;
        }
        node.width = scale_px(base.0.width, eff);
        node.height = scale_px(base.0.height, eff);
        node.column_gap = scale_px(base.0.column_gap, eff);
        node.padding = scale_rect(base.0.padding, eff);
        node.border_radius = BorderRadius::all(Val::Px(ACTION_BTN_RADIUS_PX * eff));
        let target_bg = match *inter {
            Interaction::Pressed => palette.top_bar_btn_pressed,
            Interaction::Hovered => palette.chassis_keycap_hover,
            Interaction::None => {
                if *action == SelectionBarAction::Clear {
                    Color::NONE
                } else {
                    palette.chassis_keycap
                }
            }
        };
        if bg.0 != target_bg {
            bg.0 = target_bg;
        }
        if *action == SelectionBarAction::Remove
            && let Some(children) = children_opt
        {
            for child in children.iter() {
                if let Ok(mut tc) = text_col_q.get_mut(child)
                    && tc.0 != remove_text_col
                {
                    tc.0 = remove_text_col;
                }
                if let Ok((_, _, Some(mut icon))) = icon_nodes_q.get_mut(child)
                    && icon.color != remove_text_col
                {
                    icon.color = remove_text_col;
                }
            }
        }
    }

    for (mut icon_node, base, _) in &mut icon_nodes_q {
        icon_node.width = scale_px(base.0.width, eff);
        icon_node.height = scale_px(base.0.height, eff);
    }

    for (mut tf, base) in &mut fonts_q {
        let want = bevy::text::FontSize::Px(base.0 * eff);
        if tf.font_size != want {
            tf.font_size = want;
        }
    }
}

/// Dispatches clicks on [`SelectionActionBar`] action buttons.
pub fn handle_selection_action_bar_clicks(
    mut commands: Commands,
    btns_q: Query<(&SelectionBarAction, &Interaction), Changed<Interaction>>,
) {
    let Some((action, _)) = btns_q.iter().find(|(_, i)| **i == Interaction::Pressed) else {
        return;
    };
    let act = *action;
    commands.queue(move |world: &mut World| match act {
        SelectionBarAction::Group => execute_group_selected_nodes(world),
        SelectionBarAction::Ungroup => execute_ungroup_selected_nodes(world),
        SelectionBarAction::Replace => open_replace_selected_modal(world),
        SelectionBarAction::Remove => execute_remove_selected_nodes(world),
        SelectionBarAction::Clear => {
            let ents: Vec<Entity> = world
                .query_filtered::<Entity, With<Selected>>()
                .iter(world)
                .collect();
            for e in ents {
                world.entity_mut(e).remove::<Selected>();
            }
            if let Some(mut tm) = world.get_resource_mut::<CanvasToolMode>() {
                *tm = CanvasToolMode::Navigate;
            }
        }
    });
}
