use bevy::prelude::*;

use crate::widgets::arrangement_timeline::types::ArrangementTimelineState;

const TRACK_HEIGHT_LERP_RATE: f32 = 10.0;
const TRACK_HEIGHT_SNAP_PX: f32 = 0.05;
const DEFAULT_TRACK_HEIGHT_PX: f32 = 60.0;

#[inline]
const fn sanitize_dt(dt: f32) -> f32 {
    if dt.is_finite() { dt.max(0.0) } else { 0.0 }
}

#[inline]
const fn sanitized_target(target: f32) -> f32 {
    if target.is_finite() {
        target.max(0.0)
    } else {
        DEFAULT_TRACK_HEIGHT_PX
    }
}

/// Smoothly interpolates arrangement track heights toward `target_height`.
///
/// Uses unconditionally stable exponential decay (`1.0 - (-10.0 * safe_dt).exp()`) and snaps
/// cleanly within `0.05px` so converged timelines produce zero change-detection churn.
pub fn interpolate_track_heights(
    mut timeline_q: Query<&mut ArrangementTimelineState>,
    time: Res<Time>,
) {
    let safe_dt = sanitize_dt(time.delta_secs());
    let alpha = 1.0 - (-TRACK_HEIGHT_LERP_RATE * safe_dt).exp();

    for mut state in &mut timeline_q {
        let needs_update = state.as_ref().tracks.iter().any(|t| {
            if !t.height.is_finite() || !t.target_height.is_finite() {
                return true;
            }
            let diff = sanitized_target(t.target_height) - t.height;
            if diff == 0.0 {
                false
            } else if diff.abs() < TRACK_HEIGHT_SNAP_PX {
                true
            } else {
                safe_dt > 0.0
            }
        });
        if !needs_update {
            continue;
        }

        for track in &mut state.tracks {
            let target = sanitized_target(track.target_height);
            track.target_height = target;
            if !track.height.is_finite() {
                track.height = target;
                continue;
            }
            let diff = target - track.height;
            if diff == 0.0 {
                continue;
            }
            if diff.abs() < TRACK_HEIGHT_SNAP_PX {
                track.height = target;
            } else if safe_dt > 0.0 {
                let next = track.height + diff * alpha;
                track.height = if !next.is_finite() || (target - next).abs() < TRACK_HEIGHT_SNAP_PX
                {
                    target
                } else {
                    next
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use core::time::Duration;

    use super::*;
    use crate::widgets::arrangement_timeline::types::TimelineTrackMetadata;

    #[test]
    fn test_interpolate_track_heights_never_overshoots_on_dt_spike_and_stops_churn() {
        let mut app = App::new();
        app.init_resource::<Time>();
        app.add_systems(Update, interpolate_track_heights);

        let timeline = app
            .world_mut()
            .spawn(ArrangementTimelineState {
                tracks: alloc::vec![TimelineTrackMetadata {
                    height: 60.0,
                    target_height: 140.0,
                    ..default()
                }],
                ..default()
            })
            .id();

        // Even with a 0.5s dt spike (where old `diff * dt * 10.0` exploded to 460px),
        // exponential smoothing stays strictly within (60.0, 140.0].
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(500));
        app.world_mut().run_schedule(Update);
        let h1 = app
            .world()
            .get::<ArrangementTimelineState>(timeline)
            .unwrap()
            .tracks[0]
            .height;
        assert!(
            h1 > 130.0 && h1 <= 140.0,
            "Expected monotone convergence near 140.0 on 0.5s spike, got {h1}"
        );

        // Converge and snap to exact 140.0.
        for _ in 0..3 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(250));
            app.world_mut().run_schedule(Update);
        }
        let snapped = app
            .world()
            .get::<ArrangementTimelineState>(timeline)
            .unwrap()
            .tracks[0]
            .height;
        assert_eq!(snapped, 140.0);

        // Subsequent frames must produce zero Changed<ArrangementTimelineState> ticks.
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.world_mut().clear_trackers();
        app.world_mut().run_schedule(Update);
        assert!(
            !app.world()
                .entity(timeline)
                .get_ref::<ArrangementTimelineState>()
                .unwrap()
                .is_changed()
        );
    }
}
