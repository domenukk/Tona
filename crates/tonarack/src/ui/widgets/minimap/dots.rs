//! Minimap node tiles and embedded high-resolution per-module SVG icons.

use std::collections::HashMap;

use bevy::prelude::*;

use super::{
    DIRTY_EPS, GraphEditorWorld, MINIMAP_DOT_Z_INDEX, Minimap, MinimapTransform,
    MinimapWireSegment, Selected,
};
use crate::ui::widgets::svg_path::{ModuleSvgIcon, ModuleSvgIconPriority, spawn_module_svg_icon};

pub(super) const DOT_INSET_PX: f32 = 1.5;
pub(super) const MIN_DOT_WIDTH_PX: f32 = 14.0;
pub(super) const MIN_DOT_HEIGHT_PX: f32 = 12.0;
const DOT_RADIUS_PX: f32 = 2.5;
const DOT_ACCENT_TOP_PX: f32 = 2.0;
const DOT_ICON_FILL_RATIO: f32 = 0.62;
const MIN_DOT_ICON_PX: f32 = 9.0;
const MAX_DOT_ICON_PX: f32 = 20.0;

const DOT_FILL_LIGHT: Color = Color::srgba(0.988, 0.988, 0.980, 0.96);
const DOT_FILL_DARK: Color = Color::srgba(0.19, 0.21, 0.26, 0.94);
const DEFAULT_DOT_ACCENT: Color = Color::srgba(0.46, 0.50, 0.57, 0.85);
const ICON_TINT_LIGHT_UNSELECTED: Color = Color::srgba(0.16, 0.19, 0.25, 0.86);
const ICON_TINT_LIGHT_SELECTED: Color = Color::WHITE;
const ICON_TINT_DARK_UNSELECTED: Color = Color::srgba(0.92, 0.94, 0.98, 0.90);
const ICON_TINT_DARK_SELECTED: Color = Color::srgb(0.08, 0.10, 0.14);

/// A tile on the minimap representing a module node.
#[derive(Component, Debug)]
pub struct MinimapDot {
    /// The target node entity in the main graph.
    pub target_node: Entity,
}

/// Marker on the high-resolution [`ModuleSvgIcon`] child centered inside a [`MinimapDot`].
#[derive(Component, Debug, Default)]
pub struct MinimapDotIcon;

/// Cached per-node geometry, category accent stripe color, and optional module SVG path for minimap tile sync.
#[derive(Debug, Clone, Copy)]
pub struct MinimapNodeEntry {
    pub entity: Entity,
    pub node_id: Option<uuid::Uuid>,
    pub rect: Rect,
    pub icon_svg_path: Option<&'static str>,
    pub accent_color: Option<Color>,
}

pub(super) type DotQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut Node,
        &'static mut BackgroundColor,
        &'static mut BorderColor,
        &'static MinimapDot,
        Option<&'static Children>,
    ),
    (
        Without<Minimap>,
        Without<MinimapDotIcon>,
        Without<MinimapWireSegment>,
        Without<GraphEditorWorld>,
    ),
>;

pub(super) type DotIconQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Node, &'static mut ModuleSvgIcon),
    (
        With<MinimapDotIcon>,
        Without<Minimap>,
        Without<MinimapDot>,
        Without<MinimapWireSegment>,
        Without<GraphEditorWorld>,
    ),
>;

#[must_use]
const fn minimap_dot_icon_tint(is_selected: bool, is_dark: bool) -> Color {
    match (is_dark, is_selected) {
        (false, false) => ICON_TINT_LIGHT_UNSELECTED,
        (false, true) => ICON_TINT_LIGHT_SELECTED,
        (true, false) => ICON_TINT_DARK_UNSELECTED,
        (true, true) => ICON_TINT_DARK_SELECTED,
    }
}

#[must_use]
fn compute_dot_icon_size(dot_width: f32, dot_height: f32, hud_inv: f32) -> f32 {
    let min_px = MIN_DOT_ICON_PX * hud_inv;
    let max_px = MAX_DOT_ICON_PX * hud_inv;
    (dot_width.min(dot_height) * DOT_ICON_FILL_RATIO).clamp(min_px, max_px)
}

/// Style context for synchronizing minimap tiles and their embedded module SVG icons.
pub(super) struct DotSyncStyle<'a> {
    pub transform: &'a MinimapTransform,
    pub hud_inv: f32,
    pub palette: &'a crate::ui::theme::ThemePalette,
    pub is_dark: bool,
}

pub(super) fn sync_minimap_dots(
    commands: &mut Commands,
    minimap_entity: Entity,
    (dot_query, dot_icon_query): (&mut DotQuery, &mut DotIconQuery),
    node_entries: &[MinimapNodeEntry],
    existing_dots: &mut HashMap<Entity, Entity>,
    style: DotSyncStyle<'_>,
    selected_query: &Query<Entity, With<Selected>>,
) {
    let DotSyncStyle {
        transform,
        hud_inv,
        palette,
        is_dark,
    } = style;
    existing_dots.clear();
    for (entity, _, _, _, dot, _) in &*dot_query {
        existing_dots.insert(dot.target_node, entity);
    }

    let dot_inset = DOT_INSET_PX * hud_inv;
    let min_dot_w = MIN_DOT_WIDTH_PX * hud_inv;
    let min_dot_h = MIN_DOT_HEIGHT_PX * hud_inv;
    let dot_radius = BorderRadius::all(Val::Px(DOT_RADIUS_PX * hud_inv));
    let dot_border = UiRect::top(Val::Px(DOT_ACCENT_TOP_PX * hud_inv));

    for entry in node_entries {
        let node_entity = entry.entity;
        let dot_pos = transform.world_to_minimap(entry.rect.min);
        let raw_size = entry.rect.size() * transform.scale;
        let dot_width = (raw_size.x - dot_inset).max(min_dot_w);
        let dot_height = (raw_size.y - dot_inset).max(min_dot_h);
        let icon_px = compute_dot_icon_size(dot_width, dot_height, hud_inv);

        let is_selected = selected_query.contains(node_entity);
        let bg_color = if is_selected {
            palette.minimap_node_selected
        } else if is_dark {
            DOT_FILL_DARK
        } else {
            DOT_FILL_LIGHT
        };
        let accent_border = BorderColor::from(entry.accent_color.unwrap_or(DEFAULT_DOT_ACCENT));
        let icon_tint = minimap_dot_icon_tint(is_selected, is_dark);

        if let Some(dot_entity) = existing_dots.remove(&node_entity) {
            let mut has_icon_child = false;
            match dot_query.get_mut(dot_entity) {
                Ok((_, mut node, mut bg, mut border, _, children_opt)) => {
                    let geom_changed = !matches!(node.left, Val::Px(x) if (x - dot_pos.x).abs() <= DIRTY_EPS)
                        || !matches!(node.top, Val::Px(y) if (y - dot_pos.y).abs() <= DIRTY_EPS)
                        || !matches!(node.width, Val::Px(w) if (w - dot_width).abs() <= DIRTY_EPS)
                        || !matches!(node.height, Val::Px(h) if (h - dot_height).abs() <= DIRTY_EPS);
                    if geom_changed {
                        node.left = Val::Px(dot_pos.x);
                        node.top = Val::Px(dot_pos.y);
                        node.width = Val::Px(dot_width);
                        node.height = Val::Px(dot_height);
                    }
                    if node.border != dot_border {
                        node.border = dot_border;
                    }
                    if node.border_radius != dot_radius {
                        node.border_radius = dot_radius;
                    }
                    if bg.0 != bg_color {
                        bg.0 = bg_color;
                    }
                    if *border != accent_border {
                        *border = accent_border;
                    }
                    if let Some(children) = children_opt {
                        for &child in children {
                            match dot_icon_query.get_mut(child) {
                                Ok((mut icon_node, mut svg)) => {
                                    has_icon_child = true;
                                    let size_changed = !matches!(icon_node.width, Val::Px(w) if (w - icon_px).abs() <= DIRTY_EPS)
                                        || !matches!(icon_node.height, Val::Px(h) if (h - icon_px).abs() <= DIRTY_EPS);
                                    if size_changed {
                                        icon_node.width = Val::Px(icon_px);
                                        icon_node.height = Val::Px(icon_px);
                                    }
                                    if svg.color != icon_tint {
                                        svg.color = icon_tint;
                                    }
                                    if let Some(svg_path) = entry.icon_svg_path
                                        && svg.path != svg_path
                                    {
                                        svg.path = svg_path;
                                    }
                                }
                                Err(err) => {
                                    bevy::log::trace!("Minimap dot child is not an icon: {err}");
                                }
                            }
                        }
                    }
                }
                Err(err) => {
                    bevy::log::trace!("Minimap dot entity missing from dot_query: {err}");
                }
            }
            if !has_icon_child && let Some(svg_path) = entry.icon_svg_path {
                commands.entity(dot_entity).with_children(|dot| {
                    let icon_ent = spawn_module_svg_icon(
                        dot,
                        svg_path,
                        icon_px,
                        icon_tint,
                        ModuleSvgIconPriority::Immediate,
                    );
                    dot.commands().entity(icon_ent).insert((
                        MinimapDotIcon,
                        bevy::camera::visibility::RenderLayers::layer(1),
                    ));
                });
            }
        } else {
            let dot_entity = commands
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(dot_pos.x),
                        top: Val::Px(dot_pos.y),
                        width: Val::Px(dot_width),
                        height: Val::Px(dot_height),
                        border: dot_border,
                        border_radius: dot_radius,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    BackgroundColor(bg_color),
                    accent_border,
                    crate::ui::theme::FixedThemeSurface,
                    MinimapDot {
                        target_node: node_entity,
                    },
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    GlobalTransform::default(),
                    Transform::default(),
                    GlobalZIndex(MINIMAP_DOT_Z_INDEX),
                    Visibility::default(),
                    bevy::camera::visibility::RenderLayers::layer(1),
                ))
                .with_children(|dot| {
                    if let Some(svg_path) = entry.icon_svg_path {
                        let icon_ent = spawn_module_svg_icon(
                            dot,
                            svg_path,
                            icon_px,
                            icon_tint,
                            ModuleSvgIconPriority::Immediate,
                        );
                        dot.commands().entity(icon_ent).insert((
                            MinimapDotIcon,
                            bevy::camera::visibility::RenderLayers::layer(1),
                        ));
                    }
                })
                .id();
            commands.entity(minimap_entity).add_child(dot_entity);
        }
    }

    for &orphan in existing_dots.values() {
        commands.entity(orphan).try_despawn();
    }
    existing_dots.clear();
}
