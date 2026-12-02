//! Hinted signal lanes (subtle rotated hairline patch cables) rendered behind minimap module tiles.

use std::collections::HashMap;

use bevy::prelude::*;
use uuid::Uuid;

use super::{
    DIRTY_EPS, GraphEditorWorld, MINIMAP_Z_INDEX, Minimap, MinimapDot, MinimapDotIcon,
    MinimapNodeEntry, MinimapTransform, MinimapViewportRect,
    dots::{DOT_INSET_PX, MIN_DOT_HEIGHT_PX, MIN_DOT_WIDTH_PX},
};
use crate::{audio::graph::Wire, ui::theme::Theme};

const WIRE_THICKNESS_PX: f32 = 1.25;
const WIRE_ALPHA_DARK: f32 = 0.48;
const WIRE_ALPHA_LIGHT: f32 = 0.36;
const MIN_WIRE_LENGTH_PX: f32 = 1.5;
const ANGLE_EPS_RAD: f32 = 1e-3;

/// Marker on a pooled minimap signal-lane hairline segment.
#[derive(Component, Debug, Default)]
pub struct MinimapWireSegment;

pub(super) type WireSegmentQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut Node,
        &'static mut UiTransform,
        &'static mut BackgroundColor,
    ),
    (
        With<MinimapWireSegment>,
        Without<Minimap>,
        Without<MinimapDot>,
        Without<MinimapDotIcon>,
        Without<MinimapViewportRect>,
        Without<GraphEditorWorld>,
    ),
>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SignalLaneKind {
    Midi,
    Control,
    Audio,
}

#[must_use]
fn classify_signal_lane(source_pin: &str, target_pin: &str) -> SignalLaneKind {
    let matches_any = |needle_list: &[&str]| {
        let s = source_pin.to_ascii_lowercase();
        let t = target_pin.to_ascii_lowercase();
        needle_list.iter().any(|k| s.contains(k) || t.contains(k))
    };
    if matches_any(&["midi", "events", "note"]) {
        SignalLaneKind::Midi
    } else if matches_any(&[
        "gate", "cv", "cutoff", "lfo", "mod", "freq", "pitch", "env", "trig", "clock",
    ]) {
        SignalLaneKind::Control
    } else {
        SignalLaneKind::Audio
    }
}

#[must_use]
pub(super) fn minimap_wire_color(source_pin: &str, target_pin: &str, is_dark: bool) -> Color {
    let base = match classify_signal_lane(source_pin, target_pin) {
        SignalLaneKind::Midi => Theme::WIRE_MIDI,
        SignalLaneKind::Control => Theme::WIRE_CONTROL,
        SignalLaneKind::Audio => Theme::WIRE_AUDIO,
    };
    let alpha = if is_dark {
        WIRE_ALPHA_DARK
    } else {
        WIRE_ALPHA_LIGHT
    };
    base.with_alpha(alpha)
}

#[must_use]
pub(super) fn compute_minimap_wire_endpoints(src_tile: Rect, dst_tile: Rect) -> (Vec2, Vec2) {
    let src_cy = src_tile.center().y;
    let dst_cy = dst_tile.center().y;
    if dst_tile.center().x >= src_tile.center().x {
        (
            Vec2::new(src_tile.max.x, src_cy),
            Vec2::new(dst_tile.min.x, dst_cy),
        )
    } else {
        (
            Vec2::new(src_tile.min.x, src_cy),
            Vec2::new(dst_tile.max.x, dst_cy),
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct WireSyncStyle<'a> {
    pub transform: &'a MinimapTransform,
    pub hud_inv: f32,
    pub is_dark: bool,
}

/// Reusable scratch buffers avoiding per-frame heap allocations during wire synchronization.
#[derive(Debug, Default)]
pub(super) struct MinimapWireScratch {
    pub tile_rects: HashMap<Uuid, Rect>,
    pub existing_wires: Vec<Entity>,
}

pub(super) fn sync_minimap_wires(
    commands: &mut Commands,
    minimap_entity: Entity,
    wire_query: &mut WireSegmentQuery,
    node_entries: &[MinimapNodeEntry],
    wires: &[Wire],
    scratch: &mut MinimapWireScratch,
    style: WireSyncStyle<'_>,
) {
    let WireSyncStyle {
        transform,
        hud_inv,
        is_dark,
    } = style;
    let tile_rects = &mut scratch.tile_rects;
    tile_rects.clear();
    let dot_inset = DOT_INSET_PX * hud_inv;
    let min_dot_w = MIN_DOT_WIDTH_PX * hud_inv;
    let min_dot_h = MIN_DOT_HEIGHT_PX * hud_inv;
    for entry in node_entries {
        if let Some(node_uuid) = entry.node_id {
            let pos = transform.world_to_minimap(entry.rect.min);
            let raw_size = entry.rect.size() * transform.scale;
            let size = Vec2::new(
                (raw_size.x - dot_inset).max(min_dot_w),
                (raw_size.y - dot_inset).max(min_dot_h),
            );
            tile_rects.insert(
                node_uuid,
                Rect {
                    min: pos,
                    max: pos + size,
                },
            );
        }
    }

    let thickness = WIRE_THICKNESS_PX * hud_inv;
    let radius = BorderRadius::all(Val::Px(thickness * 0.5));
    let existing = &mut scratch.existing_wires;
    existing.clear();
    existing.extend(wire_query.iter().map(|(e, _, _, _)| e));
    let mut pool_idx = 0usize;

    for wire in wires {
        let (Some(&src_tile), Some(&dst_tile)) = (
            tile_rects.get(&wire.source_node.0),
            tile_rects.get(&wire.target_node.0),
        ) else {
            continue;
        };
        let (a, b) = compute_minimap_wire_endpoints(src_tile, dst_tile);
        let delta = b - a;
        let len = delta.length();
        if len < MIN_WIRE_LENGTH_PX * hud_inv || !len.is_finite() {
            continue;
        }
        let mid = (a + b) * 0.5;
        let left = mid.x - len * 0.5;
        let top = mid.y - thickness * 0.5;
        let angle = delta.y.atan2(delta.x);
        let color = minimap_wire_color(&wire.source_pin, &wire.target_pin, is_dark);

        if let Some(&seg_entity) = existing.get(pool_idx) {
            pool_idx += 1;
            match wire_query.get_mut(seg_entity) {
                Ok((_, mut node, mut ui_tf, mut bg)) => {
                    let geom_changed = !matches!(node.left, Val::Px(x) if (x - left).abs() <= DIRTY_EPS)
                        || !matches!(node.top, Val::Px(y) if (y - top).abs() <= DIRTY_EPS)
                        || !matches!(node.width, Val::Px(w) if (w - len).abs() <= DIRTY_EPS)
                        || !matches!(node.height, Val::Px(h) if (h - thickness).abs() <= DIRTY_EPS);
                    if geom_changed {
                        node.left = Val::Px(left);
                        node.top = Val::Px(top);
                        node.width = Val::Px(len);
                        node.height = Val::Px(thickness);
                    }
                    if node.border_radius != radius {
                        node.border_radius = radius;
                    }
                    if (ui_tf.rotation.as_radians() - angle).abs() > ANGLE_EPS_RAD {
                        ui_tf.rotation = Rot2::radians(angle);
                    }
                    if bg.0 != color {
                        bg.0 = color;
                    }
                }
                Err(err) => {
                    bevy::log::trace!("Minimap wire segment entity missing: {err}");
                }
            }
        } else {
            let seg = commands
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(left),
                        top: Val::Px(top),
                        width: Val::Px(len),
                        height: Val::Px(thickness),
                        border_radius: radius,
                        ..default()
                    },
                    UiTransform::from_rotation(Rot2::radians(angle)),
                    BackgroundColor(color),
                    crate::ui::theme::FixedThemeSurface,
                    MinimapWireSegment,
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    GlobalTransform::default(),
                    Transform::default(),
                    GlobalZIndex(MINIMAP_Z_INDEX),
                    Visibility::default(),
                    bevy::camera::visibility::RenderLayers::layer(1),
                ))
                .id();
            commands.entity(minimap_entity).add_child(seg);
        }
    }

    for orphan in existing.drain(pool_idx..) {
        commands.entity(orphan).try_despawn();
    }
}
