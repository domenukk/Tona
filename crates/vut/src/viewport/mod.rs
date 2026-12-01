//! `HiDPI`- and `VutGamePlugin`-safe UI-to-`Camera::viewport` synchronization with zero idle churn.

use bevy::{
    camera::Viewport,
    prelude::*,
    ui::{ComputedNode, UiGlobalTransform},
    window::PrimaryWindow,
};

/// Synchronizes one or more `Camera::viewport` rectangles to match this UI node's exact physical box.
#[derive(Component, Debug, Clone)]
pub struct SyncCameraViewport {
    /// Target cameras whose `viewport` tracks this node.
    pub target_cameras: Vec<Entity>,
}

/// Plugin registering dirty-checked post-layout [`sync_camera_viewports`].
#[derive(Debug)]
pub struct ViewportSyncPlugin;

impl Plugin for ViewportSyncPlugin {
    fn build(&self, app: &mut App) {
        // Runs after UI layout and before rendering so resized/DPI-shifted viewports match on frame 0.
        app.add_systems(
            PostUpdate,
            sync_camera_viewports
                .run_if(any_with_component::<SyncCameraViewport>)
                .after(bevy::ui::UiSystems::Layout),
        );
    }
}

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Physical viewport pixel coordinate is finite and clamped non-negative before u32 cast"
)]
const fn round_clamp_physical(coord: f32, max_bound: u32) -> u32 {
    let non_neg = if coord.is_finite() {
        coord.round().max(0.0)
    } else {
        0.0
    };
    let px = non_neg as u32;
    if px > max_bound { max_bound } else { px }
}

type DirtySyncViewportFilter = Or<(
    Added<SyncCameraViewport>,
    Changed<SyncCameraViewport>,
    Changed<ComputedNode>,
    Changed<UiGlobalTransform>,
)>;

/// Updates linked `Camera::viewport` rectangles strictly when the window or UI node geometry changes.
///
/// In Bevy `0.20`, [`ComputedNode::size`] and [`UiGlobalTransform`] translations are already in
/// physical framebuffer pixels across all `HiDPI` scale factors and `UiScale` settings, and
/// [`UiGlobalTransform`] works identically under both `VutPlugin` and `VutGamePlugin`.
pub fn sync_camera_viewports(
    window_q: Query<'_, '_, Ref<'_, Window>, With<PrimaryWindow>>,
    dirty_nodes: Query<'_, '_, (), DirtySyncViewportFilter>,
    ui_nodes: Query<'_, '_, (&ComputedNode, &UiGlobalTransform, &SyncCameraViewport)>,
    mut cameras: Query<'_, '_, &mut Camera>,
) {
    let Ok(window) = window_q.single() else {
        return;
    };
    if !window.is_changed() && dirty_nodes.is_empty() {
        return;
    }
    let win_width = window.physical_width();
    let win_height = window.physical_height();
    if win_width == 0 || win_height == 0 {
        return;
    }

    for (node, ui_gt, sync) in &ui_nodes {
        // Physical pixel size and center from Bevy 0.20 UI layout (zero double-scale on HiDPI).
        let phys_size = node.size();
        if !phys_size.is_finite() || phys_size.x < 1.0 || phys_size.y < 1.0 {
            continue;
        }
        let phys_top_left = ui_gt.translation - phys_size * 0.5;
        let clamped_x = round_clamp_physical(phys_top_left.x, win_width.saturating_sub(1));
        let clamped_y = round_clamp_physical(phys_top_left.y, win_height.saturating_sub(1));
        let max_w = win_width.saturating_sub(clamped_x);
        let max_h = win_height.saturating_sub(clamped_y);
        let clamped_w = round_clamp_physical(phys_size.x, max_w);
        let clamped_h = round_clamp_physical(phys_size.y, max_h);
        if clamped_w == 0 || clamped_h == 0 {
            continue;
        }

        let physical_position = UVec2::new(clamped_x, clamped_y);
        let physical_size = UVec2::new(clamped_w, clamped_h);

        for &cam_entity in &sync.target_cameras {
            if let Ok(mut camera) = cameras.get_mut(cam_entity) {
                let should_update = camera.as_ref().viewport.as_ref().is_none_or(|v| {
                    v.physical_position != physical_position || v.physical_size != physical_size
                });
                if should_update {
                    camera.viewport = Some(Viewport {
                        physical_position,
                        physical_size,
                        ..default()
                    });
                }
            }
        }
    }
}
