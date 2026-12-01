use bevy::prelude::*;

use crate::ui::theme::Theme;

/// Minimum percentage change before updating layout (avoids Taffy thrashing).
const VU_METER_UPDATE_THRESHOLD: f32 = 0.5;
/// Reference frame rate (Hz) used for frame-rate-independent peak-hold decay.
const VU_METER_REFERENCE_FPS: f32 = 60.0;
/// Peak-hold multiplicative retention per 60 Hz reference frame (`exp(-3.0776 * dt)`).
const VU_METER_PEAK_DECAY_PER_FRAME: f32 = 0.95;
/// Maximum delta time (seconds) clamped per VU meter update step.
const VU_METER_MAX_DT_SECS: f32 = 0.1;
/// Duration (seconds) a new peak level is held before exponential release begins.
const VU_METER_PEAK_HOLD_DURATION_SECS: f32 = 1.0;
/// Minimum linear amplitude floor corresponding to `-80 dBFS` (guards `log10(0)`).
const MIN_LINEAR_LEVEL: f32 = 1e-4;
/// Amplitude-to-dB factor (`20 * log10(amp)`).
const DB_SCALE: f32 = 20.0;
/// Lower bound of the VU meter dB scale.
const VU_MIN_DB: f32 = -60.0;
/// Upper bound of the VU meter dB scale.
const VU_MAX_DB: f32 = 0.0;
/// Full 100% meter span.
const FULL_PERCENT: f32 = 100.0;
/// dB threshold transitioning from studio green to warm amber.
const VU_WARN_DB: f32 = -12.0;
/// dB threshold transitioning from warm amber to soft clip coral.
const VU_CLIP_DB: f32 = -3.0;
/// Width of the VU meter column in pixels.
const VU_WIDTH_PX: f32 = 20.0;
/// Height of the VU meter column in pixels.
const VU_HEIGHT_PX: f32 = 200.0;
/// Inner padding of the VU meter column in pixels.
const VU_PADDING_PX: f32 = 2.0;
/// Height of the peak-hold dash in pixels.
const VU_PEAK_DASH_PX: f32 = 2.0;
/// Subtle studio dark track background.
const VU_TRACK_BG: Color = Color::srgb(0.06, 0.065, 0.08);
/// Warm studio amber warning level color.
const VU_AMBER: Color = Color::srgb(0.95, 0.72, 0.24);
/// Soft studio coral peak/clip color.
const VU_CORAL: Color = Color::srgb(0.92, 0.36, 0.32);
/// Warm ivory-amber peak-hold marker color.
const VU_PEAK_HOLD_COLOR: Color = Color::srgb(0.96, 0.62, 0.38);

#[derive(Component, Debug, Default)]
pub struct VuMeter {
    pub rms: f32,
    pub peak: f32,
    pub peak_hold: f32,
    pub peak_hold_timer: f32,
}

#[derive(Component, Debug)]
pub struct VuMeterBar;

#[derive(Component, Debug)]
pub struct VuMeterPeakHold;

#[derive(Debug)]
pub struct VuMeterPlugin;

impl Plugin for VuMeterPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, update_vu_meters);
    }
}

pub fn spawn_vu_meter(commands: &mut Commands) {
    commands
        .spawn((
            Node {
                width: Val::Px(VU_WIDTH_PX),
                height: Val::Px(VU_HEIGHT_PX),
                flex_direction: FlexDirection::ColumnReverse,
                align_items: AlignItems::Stretch,
                justify_content: JustifyContent::FlexStart,
                padding: UiRect::all(Val::Px(VU_PADDING_PX)),
                ..default()
            },
            BackgroundColor(VU_TRACK_BG),
            VuMeter::default(),
        ))
        .with_children(|parent| {
            parent.spawn((
                Node {
                    width: Val::Percent(FULL_PERCENT),
                    height: Val::Percent(0.0),
                    ..default()
                },
                BackgroundColor(Theme::TE_GREEN),
                VuMeterBar,
            ));
            parent.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Percent(FULL_PERCENT),
                    height: Val::Px(VU_PEAK_DASH_PX),
                    bottom: Val::Percent(0.0),
                    ..default()
                },
                BackgroundColor(VU_PEAK_HOLD_COLOR),
                VuMeterPeakHold,
            ));
        });
}

type VuMeterBarQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Node, &'static mut BackgroundColor),
    (With<VuMeterBar>, Without<VuMeterPeakHold>),
>;

#[inline]
const fn sanitize_nonneg(val: f32) -> f32 {
    if val.is_finite() && val > 0.0 {
        val
    } else {
        0.0
    }
}

#[inline]
fn linear_to_vu_pct(level: f32) -> (f32, f32) {
    let db = DB_SCALE * sanitize_nonneg(level).max(MIN_LINEAR_LEVEL).log10();
    let span = VU_MAX_DB - VU_MIN_DB;
    let pct = if span > 0.0 && db.is_finite() {
        ((db - VU_MIN_DB) / span).clamp(0.0, 1.0) * FULL_PERCENT
    } else {
        0.0
    };
    (db, pct)
}

fn apply_vu_children(
    children: &Children,
    target_rms_pct: f32,
    target_hold_pct: f32,
    target_color: BackgroundColor,
    bars: &mut VuMeterBarQuery<'_, '_>,
    peak_holds: &mut Query<&mut Node, With<VuMeterPeakHold>>,
) {
    for &child in children {
        if let Ok((mut node, mut color)) = bars.get_mut(child) {
            let diff = match node.height {
                Val::Percent(v) => {
                    !v.is_finite() || (v - target_rms_pct).abs() > VU_METER_UPDATE_THRESHOLD
                }
                _ => true,
            };
            if diff {
                node.height = Val::Percent(target_rms_pct);
            }
            if *color != target_color {
                *color = target_color;
            }
        }
        if let Ok(mut node) = peak_holds.get_mut(child) {
            let diff = match node.bottom {
                Val::Percent(v) => {
                    !v.is_finite() || (v - target_hold_pct).abs() > VU_METER_UPDATE_THRESHOLD
                }
                _ => true,
            };
            if diff {
                node.bottom = Val::Percent(target_hold_pct);
            }
        }
    }
}

/// Updates VU meter RMS bars and `dt`-stable exponential peak-hold indicators.
pub fn update_vu_meters(
    time: Res<Time>,
    mut meters: Query<(&mut VuMeter, &Children)>,
    mut bars: VuMeterBarQuery<'_, '_>,
    mut peak_holds: Query<&mut Node, With<VuMeterPeakHold>>,
) {
    if meters.is_empty() {
        return;
    }
    let raw_dt = time.delta_secs();
    let nonneg_dt = if raw_dt.is_finite() {
        raw_dt.max(0.0)
    } else {
        0.0
    };
    let clamped_dt = nonneg_dt.min(VU_METER_MAX_DT_SECS);
    let peak_decay =
        (VU_METER_PEAK_DECAY_PER_FRAME.ln() * VU_METER_REFERENCE_FPS * clamped_dt).exp();

    for (mut meter, children) in &mut meters {
        let peak = sanitize_nonneg(meter.peak);
        let rms = sanitize_nonneg(meter.rms);
        let cur_hold = sanitize_nonneg(meter.peak_hold);
        let cur_timer = sanitize_nonneg(meter.peak_hold_timer);
        let all_finite = meter.rms.is_finite()
            && meter.peak.is_finite()
            && meter.peak_hold.is_finite()
            && meter.peak_hold_timer.is_finite();

        if !meter.is_changed()
            && all_finite
            && rms == 0.0
            && peak == 0.0
            && cur_hold == 0.0
            && cur_timer == 0.0
        {
            continue;
        }

        let stepped_timer = (cur_timer - nonneg_dt).max(0.0);
        let (next_hold, next_timer) = if peak > cur_hold {
            (peak, VU_METER_PEAK_HOLD_DURATION_SECS)
        } else if stepped_timer > 0.0 {
            (cur_hold, stepped_timer)
        } else {
            let decayed = cur_hold * peak_decay;
            let snapped = if decayed < MIN_LINEAR_LEVEL {
                0.0
            } else {
                decayed
            };
            (snapped, 0.0)
        };

        if !all_finite
            || (meter.peak_hold - next_hold).abs() > f32::EPSILON
            || (meter.peak_hold_timer - next_timer).abs() > f32::EPSILON
        {
            meter.rms = rms;
            meter.peak = peak;
            meter.peak_hold = next_hold;
            meter.peak_hold_timer = next_timer;
        }

        let (rms_db, target_rms_pct) = linear_to_vu_pct(rms);
        let (_, target_hold_pct) = linear_to_vu_pct(next_hold);
        let target_color = BackgroundColor(if rms_db > VU_CLIP_DB {
            VU_CORAL
        } else if rms_db > VU_WARN_DB {
            VU_AMBER
        } else {
            Theme::TE_GREEN
        });

        apply_vu_children(
            children,
            target_rms_pct,
            target_hold_pct,
            target_color,
            &mut bars,
            &mut peak_holds,
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn spawn_test_vu_meter(app: &mut App, initial_peak_hold: f32) -> Entity {
        app.world_mut()
            .spawn((
                Node::default(),
                VuMeter {
                    rms: 0.0,
                    peak: 0.0,
                    peak_hold: initial_peak_hold,
                    peak_hold_timer: 0.0,
                },
            ))
            .with_children(|parent| {
                parent.spawn((Node::default(), BackgroundColor::default(), VuMeterBar));
                parent.spawn((Node::default(), VuMeterPeakHold));
            })
            .id()
    }

    #[test]
    fn test_vu_meter_peak_hold_decay_is_framerate_independent() {
        let mut app_30hz = App::new();
        app_30hz.init_resource::<Time>();
        app_30hz.add_systems(Update, update_vu_meters);
        let meter_30hz = spawn_test_vu_meter(&mut app_30hz, 1.0);

        let mut app_60hz = App::new();
        app_60hz.init_resource::<Time>();
        app_60hz.add_systems(Update, update_vu_meters);
        let meter_60hz = spawn_test_vu_meter(&mut app_60hz, 1.0);

        app_30hz
            .world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(1.0 / 30.0));
        app_30hz.update();

        for _ in 0..2 {
            app_60hz
                .world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_secs_f32(1.0 / 60.0));
            app_60hz.update();
        }

        let hold_30 = app_30hz
            .world()
            .get::<VuMeter>(meter_30hz)
            .unwrap()
            .peak_hold;
        let hold_60 = app_60hz
            .world()
            .get::<VuMeter>(meter_60hz)
            .unwrap()
            .peak_hold;
        assert!((hold_30 - hold_60).abs() < 1e-4);
    }

    #[test]
    fn test_vu_meter_clamps_slow_frame_dt_and_non_negative_timer() {
        let mut app = App::new();
        app.init_resource::<Time>();
        app.add_systems(Update, update_vu_meters);
        let meter_entity = spawn_test_vu_meter(&mut app, 1.0);

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs(5));
        app.update();

        let meter = app.world().get::<VuMeter>(meter_entity).unwrap();
        let expected_clamped =
            VU_METER_PEAK_DECAY_PER_FRAME.powf(VU_METER_MAX_DT_SECS * VU_METER_REFERENCE_FPS);
        assert_eq!(meter.peak_hold_timer, 0.0);
        assert!((meter.peak_hold - expected_clamped).abs() < 1e-4);
    }
}
