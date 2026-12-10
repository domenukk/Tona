use bevy::prelude::*;

use crate::ui::interaction::GraphInteractions;

/// Base wire pick radius in world units at `1.0x` zoom.
const BASE_WIRE_CLICK_RADIUS: f32 = 12.0;
/// Minimum clamped wire pick radius at wide overview zoom.
const MIN_WIRE_CLICK_RADIUS: f32 = 8.0;
/// Maximum clamped wire pick radius when zoomed in closely.
const MAX_WIRE_CLICK_RADIUS: f32 = 18.0;
const MIN_PICK_ZOOM: f32 = 0.20;
const MAX_PICK_ZOOM: f32 = 5.0;

/// Checks if any wire is clicked using a zoom-aware tolerance.
#[must_use]
pub fn check_wire_click(params: &GraphInteractions) -> Option<Entity> {
    let cursor_screen = params.state.cursor_pos;
    let (camera, camera_gt, _, _) = params.camera_query.iter().next()?;
    let Ok(world_2d) = camera.viewport_to_world_2d(camera_gt, cursor_screen) else {
        debug!("check_wire_click: viewport_to_world_2d failed for cursor {cursor_screen:?}");
        return None;
    };
    let mouse_world = Vec3::new(world_2d.x, world_2d.y, 0.0);

    let zoom = params.state.zoom_level.clamp(MIN_PICK_ZOOM, MAX_PICK_ZOOM);
    let pick_radius =
        (BASE_WIRE_CLICK_RADIUS * zoom.sqrt()).clamp(MIN_WIRE_CLICK_RADIUS, MAX_WIRE_CLICK_RADIUS);
    let click_radius_sq = pick_radius * pick_radius;

    let mut best: Option<(Entity, f32)> = None;

    for (entity, cable) in params.wire_query.iter() {
        if cable.segments.len() < 2 {
            continue;
        }

        for i in 0..cable.segments.len() - 1 {
            let p1 = cable.segments[i];
            let p2 = cable.segments[i + 1];

            let segment_vec = p2 - p1;
            let point_vec = mouse_world - p1;
            let segment_len_sq = segment_vec.length_squared();

            let t = if segment_len_sq == 0.0 {
                0.0
            } else {
                (point_vec.dot(segment_vec) / segment_len_sq).clamp(0.0, 1.0)
            };

            let closest_point = p1 + segment_vec * t;
            let dist_sq = closest_point.distance_squared(mouse_world);

            if dist_sq < click_radius_sq && best.is_none_or(|(_, best_d)| dist_sq < best_d) {
                best = Some((entity, dist_sq));
            }
        }
    }

    best.map(|(entity, _)| entity)
}
