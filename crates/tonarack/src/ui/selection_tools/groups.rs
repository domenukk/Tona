//! Persistent anodized module group frames with tap-to-select, header-drag move, and 1-click ungroup.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use uuid::Uuid;
use vut::{Button, Interaction};

use super::commands::{BatchMoveNodesCommand, UngroupNodesCommand};
use crate::{
    audio::graph::NodeId,
    core::state::TonaRackState,
    ui::{
        editor::GraphEditorWorld,
        interaction::InteractionState,
        physics::NodePhysics,
        theme::Theme,
        undo::{UndoCommand, UndoStack},
        widgets::{Selected, node::NodeViewport},
    },
};

const GROUP_PAD_X_PX: f32 = 16.0;
const GROUP_PAD_TOP_PX: f32 = 36.0;
const GROUP_PAD_BOTTOM_PX: f32 = 14.0;
const GROUP_HEADER_HEIGHT_PX: f32 = 24.0;
const GROUP_BORDER_PX: f32 = 1.5;
const GROUP_RADIUS_PX: f32 = 7.0;
const GROUP_Z_INDEX: i32 = 2;
const GROUP_TITLE_FONT_PX: f32 = 11.5;
const GROUP_CLOSE_BTN_SIZE_PX: f32 = 18.0;
const GROUP_FALLBACK_NODE_SIZE: Vec2 = Vec2::new(210.0, 120.0);
const MIN_MEASURED_NODE_PX: f32 = 16.0;
const MIN_SAFE_ZOOM: f32 = 0.05;
const HEADER_TAP_MAX_DIST_PX: f32 = 6.0;
const COMMIT_MOVE_MIN_DIST_PX: f32 = 1.0;

const GROUP_ACCENTS: [Color; 4] = [
    Color::srgb(0.24, 0.56, 0.88),
    Color::srgb(0.0, 0.62, 0.38),
    Color::srgb(0.85, 0.52, 0.04),
    Color::srgb(0.56, 0.44, 0.86),
];
const GROUP_PIP_SIZE_PX: f32 = 6.5;

/// Root bounding frame entity inside [`GraphEditorWorld`] representing a [`crate::core::state::NodeGroupDef`].
#[derive(Component, Debug, Clone, Copy)]
pub struct NodeGroupFrame(pub Uuid);

/// Draggable/clickable header bar inside a [`NodeGroupFrame`].
#[derive(Component, Debug, Clone, Copy)]
pub struct NodeGroupHeader(pub Uuid);

/// Text readout inside [`NodeGroupHeader`] displaying `"<name> · <count>"`.
#[derive(Component, Debug, Clone, Copy)]
pub struct NodeGroupTitleText(pub Uuid);

/// Micro-button inside [`NodeGroupHeader`] that ungroups the cluster.
#[derive(Component, Debug, Clone, Copy)]
pub struct NodeGroupUngroupBtn(pub Uuid);

/// Active pointer/touch drag state when dragging a [`NodeGroupHeader`].
#[derive(Resource, Debug, Default)]
pub struct GroupHeaderDragState {
    pub active_group: Option<Uuid>,
    pub start_screen: Vec2,
    pub last_screen: Vec2,
    pub initial_positions: Vec<(NodeId, Vec2)>,
}

fn group_accent_color(index: u8) -> Color {
    GROUP_ACCENTS[usize::from(index) % GROUP_ACCENTS.len()]
}

fn spawn_group_frame(
    commands: &mut Commands,
    world_entity: Entity,
    font: &Handle<Font>,
    group: &crate::core::state::NodeGroupDef,
    bounds: Rect,
    member_count: usize,
) {
    // Spawn with canonical Light tokens so PostUpdate `apply_workspace_theme_system`
    // hydrates Dark Mode on the same frame and preserves bijective Light <-> Dark switching.
    let palette = crate::ui::theme::ThemePalette::LIGHT;
    let accent = group_accent_color(group.accent_index);
    let size = bounds.size();
    let frame = commands
        .spawn((
            Name::new(format!("Group: {}", group.name)),
            NodeGroupFrame(group.id),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(bounds.min.x),
                top: Val::Px(bounds.min.y),
                width: Val::Px(size.x),
                height: Val::Px(size.y),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(GROUP_BORDER_PX)),
                border_radius: BorderRadius::all(Val::Px(GROUP_RADIUS_PX)),
                ..default()
            },
            BackgroundColor(palette.group_frame_bg),
            BorderColor::from(palette.group_frame_border),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            GlobalZIndex(GROUP_Z_INDEX),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|root| {
            root.spawn((
                Button,
                NodeGroupHeader(group.id),
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(GROUP_HEADER_HEIGHT_PX),
                    padding: UiRect::horizontal(Val::Px(9.0)),
                    border: UiRect::bottom(Val::Px(1.0)),
                    border_radius: BorderRadius::top(Val::Px(GROUP_RADIUS_PX - 1.0)),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    ..default()
                },
                BackgroundColor(palette.group_header_bg),
                BorderColor::from(palette.chassis_seam),
                Interaction::None,
                Transform::default(),
                GlobalTransform::default(),
            ))
            .with_children(|hdr| {
                hdr.spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(6.0),
                        ..default()
                    },
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                ))
                .with_children(|title_wrap| {
                    title_wrap.spawn((
                        Node {
                            width: Val::Px(GROUP_PIP_SIZE_PX),
                            height: Val::Px(GROUP_PIP_SIZE_PX),
                            border_radius: BorderRadius::all(Val::Percent(50.0)),
                            flex_shrink: 0.0,
                            ..default()
                        },
                        BackgroundColor(accent),
                        crate::ui::theme::FixedThemeSurface,
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                    ));
                    title_wrap.spawn((
                        NodeGroupTitleText(group.id),
                        Text::new(format!("{}  ·  {member_count}", group.name)),
                        TextFont {
                            font: bevy::text::FontSource::Handle(font.clone()),
                            font_size: bevy::text::FontSize::Px(GROUP_TITLE_FONT_PX),
                            ..default()
                        },
                        TextLayout::no_wrap(),
                        TextColor(palette.ink_primary),
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                    ));
                });
                hdr.spawn((
                    Button,
                    NodeGroupUngroupBtn(group.id),
                    Node {
                        width: Val::Px(GROUP_CLOSE_BTN_SIZE_PX),
                        height: Val::Px(GROUP_CLOSE_BTN_SIZE_PX),
                        border_radius: BorderRadius::all(Val::Px(3.5)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(Color::NONE),
                    Interaction::None,
                    Transform::default(),
                    GlobalTransform::default(),
                ))
                .with_children(|btn| {
                    crate::ui::widgets::svg_icons::spawn_svg_icon(
                        btn,
                        crate::ui::widgets::svg_icons::SvgIconKind::CloseX,
                        10.5,
                        palette.ink_secondary,
                    );
                });
            });
        })
        .id();
    commands.entity(world_entity).add_child(frame);
}

type MemberLayoutQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static NodeId,
        &'static Node,
        Option<&'static NodePhysics>,
        Option<&'static ComputedNode>,
    ),
    (With<NodeViewport>, Without<NodeGroupFrame>),
>;

type GroupFrameLayoutQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static NodeGroupFrame, &'static mut Node), Without<NodeViewport>>;

type GroupReconcileResources<'w> = (
    Option<Res<'w, TonaRackState>>,
    Option<Res<'w, AssetServer>>,
    Option<Res<'w, UiScale>>,
);

/// Reconciles [`NodeGroupFrame`] entities against [`TonaRackState::groups`] and keeps bounds snug.
pub fn reconcile_and_layout_node_groups(
    mut commands: Commands,
    (state, asset_server, ui_scale): GroupReconcileResources,
    world_q: Query<Entity, With<GraphEditorWorld>>,
    members_q: MemberLayoutQuery,
    mut frames_q: GroupFrameLayoutQuery,
    mut titles_q: Query<(&NodeGroupTitleText, &mut Text)>,
    children_q: Query<&Children>,
) {
    let Some(state) = state else {
        return;
    };
    if state.groups.is_empty() && frames_q.is_empty() {
        return;
    }

    let scale = ui_scale.map_or(1.0, |s| s.0.max(MIN_SAFE_ZOOM));
    let mut group_bounds: HashMap<Uuid, (Vec2, Vec2, usize)> = HashMap::new();

    for (nid, node, phys, computed) in &members_q {
        let Some(gid) = state.nodes.get(&nid.0).and_then(|nd| nd.group_id) else {
            continue;
        };
        if !state.groups.contains_key(&gid) {
            continue;
        }
        let pos = phys.map_or_else(
            || {
                let lx = match node.left {
                    Val::Px(v) => v,
                    _ => 0.0,
                };
                let ty = match node.top {
                    Val::Px(v) => v,
                    _ => 0.0,
                };
                Vec2::new(lx, ty)
            },
            |p| p.current_position,
        );
        let logical_size = computed.map_or(GROUP_FALLBACK_NODE_SIZE, |cn| {
            let raw = cn.size() * cn.inverse_scale_factor / scale;
            if raw.x >= MIN_MEASURED_NODE_PX && raw.y >= MIN_MEASURED_NODE_PX {
                raw
            } else {
                GROUP_FALLBACK_NODE_SIZE
            }
        });
        let br = pos + logical_size;
        group_bounds
            .entry(gid)
            .and_modify(|(min_v, max_v, count)| {
                *min_v = min_v.min(pos);
                *max_v = max_v.max(br);
                *count += 1;
            })
            .or_insert((pos, br, 1));
    }

    let mut existing: HashSet<Uuid> = HashSet::new();
    for (entity, frame, mut fnode) in &mut frames_q {
        if let Some(&(min_v, max_v, _)) = group_bounds.get(&frame.0)
            && state.groups.contains_key(&frame.0)
        {
            existing.insert(frame.0);
            let rect = Rect::from_corners(
                Vec2::new(min_v.x - GROUP_PAD_X_PX, min_v.y - GROUP_PAD_TOP_PX),
                Vec2::new(max_v.x + GROUP_PAD_X_PX, max_v.y + GROUP_PAD_BOTTOM_PX),
            );
            let left = Val::Px(rect.min.x);
            let top = Val::Px(rect.min.y);
            let width = Val::Px(rect.width());
            let height = Val::Px(rect.height());
            if fnode.left != left
                || fnode.top != top
                || fnode.width != width
                || fnode.height != height
            {
                fnode.left = left;
                fnode.top = top;
                fnode.width = width;
                fnode.height = height;
            }
        } else {
            crate::ui::despawn_with_children(&mut commands, entity, &children_q);
        }
    }

    for (title_marker, mut txt) in &mut titles_q {
        if let (Some(def), Some(&(_, _, count))) = (
            state.groups.get(&title_marker.0),
            group_bounds.get(&title_marker.0),
        ) {
            let expected = format!("{}  ·  {count}", def.name);
            if txt.0 != expected {
                txt.0 = expected;
            }
        }
    }

    let Some(world_entity) = world_q.iter().next() else {
        return;
    };
    let Some(asset_server) = asset_server else {
        return;
    };
    let mut font_opt: Option<Handle<Font>> = None;

    for (&gid, &(min_v, max_v, count)) in &group_bounds {
        if existing.contains(&gid) {
            continue;
        }
        if let Some(def) = state.groups.get(&gid) {
            let font = font_opt
                .get_or_insert_with(|| asset_server.load(Theme::font_main()))
                .clone();
            let rect = Rect::from_corners(
                Vec2::new(min_v.x - GROUP_PAD_X_PX, min_v.y - GROUP_PAD_TOP_PX),
                Vec2::new(max_v.x + GROUP_PAD_X_PX, max_v.y + GROUP_PAD_BOTTOM_PX),
            );
            spawn_group_frame(&mut commands, world_entity, &font, def, rect, count);
        }
    }
}

type GroupMemberDragQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static NodeId,
        &'static mut Node,
        Option<&'static mut NodePhysics>,
    ),
    With<NodeViewport>,
>;

type GroupPointerInputs<'w> = (
    Res<'w, ButtonInput<MouseButton>>,
    Res<'w, Touches>,
    Res<'w, ButtonInput<KeyCode>>,
);

type GroupHeaderWidgetsQuery<'w, 's> = (
    Query<
        'w,
        's,
        (&'static NodeGroupHeader, Ref<'static, Interaction>),
        Without<NodeGroupUngroupBtn>,
    >,
    Query<'w, 's, (&'static NodeGroupUngroupBtn, &'static Interaction), Changed<Interaction>>,
);

/// Handles group header click (select group), header drag (move group), and `×` ungroup clicks.
pub fn handle_node_group_interactions(
    mut commands: Commands,
    mut drag: ResMut<GroupHeaderDragState>,
    (mut state, interaction_state): (Option<ResMut<TonaRackState>>, Option<Res<InteractionState>>),
    (mouse, touches, keyboard): GroupPointerInputs,
    (headers_q, ungroup_q): GroupHeaderWidgetsQuery,
    mut members_q: GroupMemberDragQuery,
    selected_q: Query<Entity, With<Selected>>,
) {
    for (btn, inter) in &ungroup_q {
        if *inter == Interaction::Pressed {
            let gid = btn.0;
            drag.active_group = None;
            commands.queue(move |world: &mut World| {
                let mut cmd = UngroupNodesCommand::new(vec![gid]);
                if world.contains_resource::<UndoStack>() {
                    world.resource_scope(|world, mut stack: Mut<UndoStack>| {
                        stack.push(cmd, world);
                    });
                } else {
                    cmd.execute(world);
                }
            });
            return;
        }
    }

    let cursor = interaction_state
        .as_deref()
        .map_or(Vec2::ZERO, |s| s.cursor_pos);
    let zoom = interaction_state
        .as_deref()
        .map_or(1.0, |s| s.zoom_level.max(MIN_SAFE_ZOOM));

    if let Some(active_gid) = drag.active_group {
        let held = mouse.pressed(MouseButton::Left) || touches.iter().next().is_some();
        if held {
            let delta = (cursor - drag.last_screen) / zoom;
            drag.last_screen = cursor;
            if delta.length_squared() > 0.0
                && let Some(ref mut st) = state
            {
                for (_, nid, mut node, phys) in &mut members_q {
                    if st.nodes.get(&nid.0).and_then(|n| n.group_id) != Some(active_gid) {
                        continue;
                    }
                    let next_pos = if let Some(mut p) = phys {
                        p.current_position += delta;
                        p.target_position += delta;
                        p.velocity = Vec2::ZERO;
                        node.left = Val::Px(p.current_position.x);
                        node.top = Val::Px(p.current_position.y);
                        p.current_position
                    } else {
                        let nx = match node.left {
                            Val::Px(v) => v + delta.x,
                            _ => delta.x,
                        };
                        let ny = match node.top {
                            Val::Px(v) => v + delta.y,
                            _ => delta.y,
                        };
                        node.left = Val::Px(nx);
                        node.top = Val::Px(ny);
                        Vec2::new(nx, ny)
                    };
                    if let Some(nd) = st.nodes.get_mut(&nid.0) {
                        nd.position = next_pos;
                    }
                }
            }
            return;
        }

        // Release: commit atomic BatchMoveNodesCommand if dragged beyond tap threshold.
        let moved_screen = cursor.distance(drag.start_screen);
        if moved_screen > HEADER_TAP_MAX_DIST_PX
            && let Some(ref st) = state
        {
            let moves: Vec<(NodeId, Vec2, Vec2)> = drag
                .initial_positions
                .iter()
                .filter_map(|&(nid, old_p)| {
                    let new_p = st.nodes.get(&nid.0)?.position;
                    (new_p.distance(old_p) >= COMMIT_MOVE_MIN_DIST_PX)
                        .then_some((nid, old_p, new_p))
                })
                .collect();
            if !moves.is_empty() {
                commands.queue(move |world: &mut World| {
                    if world.contains_resource::<UndoStack>() {
                        let cmd = BatchMoveNodesCommand::new(moves);
                        world.resource_scope(|world, mut stack: Mut<UndoStack>| {
                            stack.push(cmd, world);
                        });
                    }
                });
            }
        }
        drag.active_group = None;
        drag.initial_positions.clear();
        return;
    }

    let Some(ref st) = state else {
        return;
    };
    for (hdr, inter) in &headers_q {
        if inter.is_changed() && *inter == Interaction::Pressed {
            let gid = hdr.0;
            let shift = keyboard.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
            if !shift {
                for ent in &selected_q {
                    commands.entity(ent).remove::<Selected>();
                }
            }
            drag.initial_positions.clear();
            for (ent, nid, _, phys) in &members_q {
                if let Some(nd) = st.nodes.get(&nid.0)
                    && nd.group_id == Some(gid)
                {
                    commands.entity(ent).insert(Selected);
                    let pos = phys.map_or(nd.position, |p| p.current_position);
                    drag.initial_positions.push((*nid, pos));
                }
            }
            drag.active_group = Some(gid);
            drag.start_screen = cursor;
            drag.last_screen = cursor;
            break;
        }
    }
}
