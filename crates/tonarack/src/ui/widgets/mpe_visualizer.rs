use bevy::prelude::*;

use crate::{audio::midi_mapping::MpeState, ui::theme::Theme};

const MPE_CHANNELS: usize = 16;
const MPE_BOTTOM_PX: f32 = 60.0;
const MPE_LEFT_PX: f32 = 310.0;
const MPE_SIZE_PX: f32 = 200.0;
const MPE_RADIUS_PX: f32 = 8.0;
const MPE_Z_INDEX: i32 = 80;
/// Maximum delta time (seconds) clamped per MPE fade update step.
const MPE_MAX_DT_SECS: f32 = 0.1;
const TOUCH_INITIAL_SIZE_PX: f32 = 10.0;
/// Minimum dot diameter in pixels at zero pressure.
const TOUCH_MIN_SIZE_PX: f32 = 5.0;
/// Additional dot diameter range in pixels at full pressure.
const TOUCH_PRESSURE_SIZE_PX: f32 = 25.0;
/// Minimum opacity for active touch dots.
const TOUCH_BASE_ALPHA: f32 = 0.5;
/// Additional opacity range scaled by pressure.
const TOUCH_PRESSURE_ALPHA_RANGE: f32 = 0.5;
/// Base fade-out speed (progress units per second).
const TOUCH_BASE_FADE_RATE: f32 = 2.0;
/// Additional fade-out speed scaled by lift velocity.
const TOUCH_LIFT_FADE_RATE: f32 = 5.0;
const PERCENT_SCALE: f32 = 100.0;
const MIN_MPE_UI_SCALE: f32 = 0.20;
const MAX_MPE_UI_SCALE: f32 = 5.0;
const SCALE_SYNC_EPS: f32 = 1e-4;
const MPE_PANEL_BG: Color = Color::srgba(0.09, 0.095, 0.11, 0.92);
const MPE_PANEL_HAIRLINE: Color = Color::srgba(1.0, 1.0, 1.0, 0.10);

#[derive(Component, Debug, Default)]
pub struct MpeVisualizerRoot;

#[derive(Component, Debug)]
pub struct MpeTouchPoint {
    pub channel: usize,
    pub fade_progress: f32,
}

pub fn spawn_mpe_visualizer(
    mut commands: Commands,
    overlay_camera: Query<Entity, With<crate::ui::editor::OverlayCamera>>,
) {
    let Some(overlay_cam) = overlay_camera.iter().next() else {
        warn!("MPE Visualizer spawned before OverlayCamera!");
        return;
    };

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(MPE_BOTTOM_PX),
                left: Val::Px(MPE_LEFT_PX),
                width: Val::Px(MPE_SIZE_PX),
                height: Val::Px(MPE_SIZE_PX),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(MPE_RADIUS_PX)),
                overflow: Overflow::clip(),
                ..default()
            },
            BorderColor::from(MPE_PANEL_HAIRLINE),
            BackgroundColor(MPE_PANEL_BG),
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            MpeVisualizerRoot,
            bevy::camera::visibility::RenderLayers::layer(1),
            GlobalZIndex(MPE_Z_INDEX),
            UiTargetCamera(overlay_cam),
            Visibility::Hidden,
        ))
        .with_children(|container| {
            for i in 0..MPE_CHANNELS {
                container.spawn((
                    Node {
                        width: Val::Px(TOUCH_INITIAL_SIZE_PX),
                        height: Val::Px(TOUCH_INITIAL_SIZE_PX),
                        position_type: PositionType::Absolute,
                        left: Val::Percent(50.0),
                        top: Val::Percent(50.0),
                        border_radius: BorderRadius::all(Val::Percent(50.0)),
                        margin: UiRect {
                            left: Val::Px(-TOUCH_INITIAL_SIZE_PX * 0.5),
                            top: Val::Px(-TOUCH_INITIAL_SIZE_PX * 0.5),
                            ..default()
                        },
                        ..default()
                    },
                    BackgroundColor(Theme::ACCENT_PRIMARY),
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    MpeTouchPoint {
                        channel: i,
                        fade_progress: 1.0,
                    },
                    Visibility::Hidden,
                ));
            }
        });
}

type MpeRootQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Visibility, &'static mut Node),
    (With<MpeVisualizerRoot>, Without<MpeTouchPoint>),
>;

const fn clamp_unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Updates MPE touch dots while visible and skips component writes when idle.
///
/// Scales the overlay panel and touch points inversely with `UiScale` and clamps
/// frame delta time so stalls never snap fade-outs instantaneously.
pub fn update_mpe_visualizer(
    mpe_state: Res<MpeState>,
    time: Res<Time>,
    ui_scale: Option<Res<UiScale>>,
    mut root_query: MpeRootQuery,
    mut query: Query<(
        &mut MpeTouchPoint,
        &mut Node,
        &mut Visibility,
        &mut BackgroundColor,
    )>,
    mut was_visible: Local<bool>,
    mut last_applied_scale: Local<f32>,
) {
    let any_channel_active = mpe_state.channels.iter().any(|ch| ch.active);
    if !any_channel_active && !*was_visible {
        let needs_cleanup = query.iter().any(|(touch, _, vis, _)| {
            *vis != Visibility::Hidden
                || (touch.fade_progress < 1.0 && touch.channel < mpe_state.channels.len())
        });
        if !needs_cleanup {
            return;
        }
    }

    let raw_dt = time.delta_secs();
    let dt = if raw_dt.is_finite() {
        raw_dt.clamp(0.0, MPE_MAX_DT_SECS)
    } else {
        0.0
    };
    let raw_scale = ui_scale.map_or(1.0, |s| s.0);
    let clamped_scale = if raw_scale.is_finite() {
        raw_scale.clamp(MIN_MPE_UI_SCALE, MAX_MPE_UI_SCALE)
    } else {
        1.0
    };
    let inv_scale = 1.0 / clamped_scale;

    let mut any_visible = false;
    for (mut touch, mut node, mut visibility, mut bg) in &mut query {
        let Some(ch_state) = mpe_state.channels.get(touch.channel) else {
            if *visibility != Visibility::Hidden {
                *visibility = Visibility::Hidden;
            }
            continue;
        };
        let pressure = clamp_unit(ch_state.pressure);
        if ch_state.active {
            if touch.fade_progress != 0.0 {
                touch.fade_progress = 0.0;
            }
            if *visibility != Visibility::Visible {
                *visibility = Visibility::Visible;
            }
            any_visible = true;

            let pitch_bend = if ch_state.pitch_bend.is_finite() {
                ch_state.pitch_bend
            } else {
                0.0
            };
            let timbre = if ch_state.timbre.is_finite() {
                ch_state.timbre
            } else {
                0.5
            };
            let x = f32::midpoint(pitch_bend, 1.0).clamp(0.0, 1.0);
            let y = (1.0 - timbre).clamp(0.0, 1.0);
            let size = (TOUCH_MIN_SIZE_PX + pressure * TOUCH_PRESSURE_SIZE_PX) * inv_scale;

            node.left = Val::Percent(x * PERCENT_SCALE);
            node.top = Val::Percent(y * PERCENT_SCALE);
            node.width = Val::Px(size);
            node.height = Val::Px(size);
            node.margin.left = Val::Px(-size * 0.5);
            node.margin.top = Val::Px(-size * 0.5);

            let target_bg = Theme::ACCENT_PRIMARY
                .with_alpha(TOUCH_BASE_ALPHA + pressure * TOUCH_PRESSURE_ALPHA_RANGE);
            if bg.0 != target_bg {
                bg.0 = target_bg;
            }
        } else if touch.fade_progress < 1.0 {
            let speed = TOUCH_BASE_FADE_RATE + clamp_unit(ch_state.lift) * TOUCH_LIFT_FADE_RATE;
            touch.fade_progress = (touch.fade_progress + dt * speed).min(1.0);

            if touch.fade_progress >= 1.0 {
                if *visibility != Visibility::Hidden {
                    *visibility = Visibility::Hidden;
                }
            } else {
                let rem = 1.0 - touch.fade_progress;
                let size =
                    (TOUCH_MIN_SIZE_PX + pressure * TOUCH_PRESSURE_SIZE_PX) * rem * inv_scale;
                node.width = Val::Px(size);
                node.height = Val::Px(size);
                node.margin.left = Val::Px(-size * 0.5);
                node.margin.top = Val::Px(-size * 0.5);

                let target_bg = Theme::ACCENT_PRIMARY
                    .with_alpha((TOUCH_BASE_ALPHA + pressure * TOUCH_PRESSURE_ALPHA_RANGE) * rem);
                if bg.0 != target_bg {
                    bg.0 = target_bg;
                }
                any_visible = true;
            }
        } else if *visibility != Visibility::Hidden {
            *visibility = Visibility::Hidden;
        }
    }

    *was_visible = any_visible;
    let rescale_root = any_visible && (clamped_scale - *last_applied_scale).abs() > SCALE_SYNC_EPS;
    if rescale_root {
        *last_applied_scale = clamped_scale;
    }

    let target_vis = if any_visible {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
    for (mut root_vis, mut root_node) in &mut root_query {
        if *root_vis != target_vis {
            *root_vis = target_vis;
        }
        if rescale_root {
            root_node.bottom = Val::Px(MPE_BOTTOM_PX * inv_scale);
            root_node.left = Val::Px(MPE_LEFT_PX * inv_scale);
            root_node.width = Val::Px(MPE_SIZE_PX * inv_scale);
            root_node.height = Val::Px(MPE_SIZE_PX * inv_scale);
            root_node.border = UiRect::all(Val::Px(inv_scale));
            root_node.border_radius = BorderRadius::all(Val::Px(MPE_RADIUS_PX * inv_scale));
        }
    }
}

#[derive(Debug)]
pub struct MpeVisualizerPlugin;

impl Plugin for MpeVisualizerPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, update_mpe_visualizer);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn test_mpe_visualizer_clamps_positions_dt_channels_and_skips_idle_dirtying() {
        let mut app = App::new();
        app.init_resource::<Time>();
        let mut mpe = MpeState::default();
        mpe.channels[0].active = true;
        mpe.channels[0].pitch_bend = 5.0;
        mpe.channels[0].timbre = -2.0;
        mpe.channels[0].pressure = 0.5;
        app.insert_resource(mpe);
        app.add_systems(Update, update_mpe_visualizer);

        let active_dot = app
            .world_mut()
            .spawn((
                Node::default(),
                BackgroundColor::default(),
                MpeTouchPoint {
                    channel: 0,
                    fade_progress: 1.0,
                },
                Visibility::Hidden,
            ))
            .id();
        let idle_dot = app
            .world_mut()
            .spawn((
                Node::default(),
                BackgroundColor::default(),
                MpeTouchPoint {
                    channel: 1,
                    fade_progress: 1.0,
                },
                Visibility::Hidden,
            ))
            .id();
        let oob_dot = app
            .world_mut()
            .spawn((
                Node::default(),
                BackgroundColor::default(),
                MpeTouchPoint {
                    channel: 99,
                    fade_progress: 0.0,
                },
                Visibility::Visible,
            ))
            .id();

        app.world_mut().clear_trackers();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs(2));
        app.world_mut().run_schedule(Update);

        let active_node = app.world().get::<Node>(active_dot).unwrap();
        assert_eq!(active_node.left, Val::Percent(100.0));
        assert_eq!(active_node.top, Val::Percent(100.0));

        assert_eq!(
            *app.world().get::<Visibility>(oob_dot).unwrap(),
            Visibility::Hidden
        );
        assert!(
            !app.world()
                .entity(idle_dot)
                .get_ref::<Visibility>()
                .unwrap()
                .is_changed(),
            "Idle hidden MPE touch point must not dirty Visibility"
        );

        // Release active dot and verify slow frame dt is clamped to MPE_MAX_DT_SECS.
        app.world_mut().resource_mut::<MpeState>().channels[0].active = false;
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs(5));
        app.world_mut().run_schedule(Update);

        let fading_touch = app.world().get::<MpeTouchPoint>(active_dot).unwrap();
        assert!(
            fading_touch.fade_progress < 1.0,
            "Slow frame fade must clamp dt to {MPE_MAX_DT_SECS}s instead of instant snap, got {}",
            fading_touch.fade_progress
        );
    }
}
