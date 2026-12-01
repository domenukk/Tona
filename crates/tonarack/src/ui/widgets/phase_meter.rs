use bevy::prelude::*;

use crate::ui::theme::Theme;

/// Minimum change in position percentage before updating layout.
const PHASE_METER_UPDATE_THRESHOLD: f32 = 0.25;
/// Height of the phase meter strip in pixels.
const PHASE_METER_HEIGHT_PX: f32 = 24.0;
/// Width of the moving phase indicator bar in pixels.
const PHASE_BAR_WIDTH_PX: f32 = 10.0;
/// Half-width negative left margin centering `PhaseMeterBar` on `Val::Percent(target_pct)`.
const PHASE_BAR_HALF_WIDTH_PX: f32 = PHASE_BAR_WIDTH_PX * 0.5;
/// Center percentage (`phase_drift == 0.0`).
const CENTER_PERCENT: f32 = 50.0;
/// Full 100% span.
const FULL_PERCENT: f32 = 100.0;
/// Number of interior grid subdivisions on each side of center (`7 * 6.25% = 43.75%`, all inside `(0, 100)%`).
const PHASE_GRID_HALF_STEPS: i32 = 7;
/// Grid tick step in percent (`6.25%` per subdivision, keeping every tick strictly in `6.25%..=93.75%`).
const PHASE_GRID_STEP_PCT: f32 = 6.25;
/// Subdivisions per major beat tick mark.
const PHASE_GRID_BEAT_INTERVAL: i32 = 4;
/// Width of major beat grid lines in pixels.
const BEAT_LINE_WIDTH_PX: f32 = 2.0;
/// Width of minor subdivision grid lines in pixels.
const SUBDIV_LINE_WIDTH_PX: f32 = 1.0;
/// Height percentage of major beat grid lines.
const BEAT_LINE_HEIGHT_PCT: f32 = 80.0;
/// Height percentage of minor subdivision grid lines.
const SUBDIV_LINE_HEIGHT_PCT: f32 = 40.0;
/// Subtle dark inset background for the phase meter.
const PHASE_TRACK_BG: Color = Color::srgb(0.06, 0.065, 0.08);
/// Muted warm-grey tick mark color.
const PHASE_GRID_COLOR: Color = Color::srgb(0.28, 0.30, 0.34);
/// Mid-drift warm studio amber color.
const PHASE_AMBER_RGB: [f32; 3] = [0.95, 0.72, 0.24];
/// Full-drift soft studio coral color.
const PHASE_CORAL_RGB: [f32; 3] = [0.92, 0.36, 0.32];
/// Synced studio mint-green RGB channels (matches [`Theme::TE_GREEN`]).
const PHASE_GREEN_RGB: [f32; 3] = [0.20, 0.90, 0.50];

#[derive(Component, Debug, Default)]
pub struct PhaseMeter {
    pub phase_drift: f32,
}

#[derive(Component, Debug)]
pub struct PhaseMeterBar;

#[derive(Component, Debug)]
pub struct PhaseMeterGrid;

#[derive(Debug)]
pub struct PhaseMeterPlugin;

impl Plugin for PhaseMeterPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, update_phase_meter);
    }
}

pub fn spawn_phase_meter(commands: &mut Commands) {
    commands
        .spawn((
            Node {
                width: Val::Percent(FULL_PERCENT),
                height: Val::Px(PHASE_METER_HEIGHT_PX),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                position_type: PositionType::Relative,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(PHASE_TRACK_BG),
            PhaseMeter::default(),
        ))
        .with_children(|parent| {
            for i in -PHASE_GRID_HALF_STEPS..=PHASE_GRID_HALF_STEPS {
                let left_pct =
                    (CENTER_PERCENT + (i as f32) * PHASE_GRID_STEP_PCT).clamp(0.0, FULL_PERCENT);
                let is_beat = i % PHASE_GRID_BEAT_INTERVAL == 0;
                parent.spawn((
                    Node {
                        width: Val::Px(if is_beat {
                            BEAT_LINE_WIDTH_PX
                        } else {
                            SUBDIV_LINE_WIDTH_PX
                        }),
                        height: Val::Percent(if is_beat {
                            BEAT_LINE_HEIGHT_PCT
                        } else {
                            SUBDIV_LINE_HEIGHT_PCT
                        }),
                        position_type: PositionType::Absolute,
                        left: Val::Percent(left_pct),
                        ..default()
                    },
                    BackgroundColor(PHASE_GRID_COLOR),
                    PhaseMeterGrid,
                ));
            }

            parent.spawn((
                Node {
                    width: Val::Px(PHASE_BAR_WIDTH_PX),
                    height: Val::Percent(FULL_PERCENT),
                    position_type: PositionType::Absolute,
                    left: Val::Percent(CENTER_PERCENT),
                    margin: UiRect::left(Val::Px(-PHASE_BAR_HALF_WIDTH_PX)),
                    ..default()
                },
                BackgroundColor(Theme::TE_GREEN),
                PhaseMeterBar,
            ));
        });
}

#[must_use]
const fn studio_phase_color(abs_drift: f32) -> Color {
    let t = abs_drift.clamp(0.0, 1.0);
    let (a, b, local) = if t < 0.5 {
        (PHASE_GREEN_RGB, PHASE_AMBER_RGB, t * 2.0)
    } else {
        (PHASE_AMBER_RGB, PHASE_CORAL_RGB, (t - 0.5) * 2.0)
    };
    Color::srgb(
        a[0] + (b[0] - a[0]) * local,
        a[1] + (b[1] - a[1]) * local,
        a[2] + (b[2] - a[2]) * local,
    )
}

/// Updates each `PhaseMeter`'s own child `PhaseMeterBar` independently when its drift changes.
fn update_phase_meter(
    meter_query: Query<(&PhaseMeter, &Children), Changed<PhaseMeter>>,
    mut bar_query: Query<(&mut Node, &mut BackgroundColor), With<PhaseMeterBar>>,
) {
    let center_margin = Val::Px(-PHASE_BAR_HALF_WIDTH_PX);
    for (meter, children) in &meter_query {
        let drift = if meter.phase_drift.is_finite() {
            meter.phase_drift.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let target_pct = (drift + 1.0) * CENTER_PERCENT;
        let target_color = BackgroundColor(studio_phase_color(drift.abs()));

        for &child in children {
            if let Ok((mut node, mut color)) = bar_query.get_mut(child) {
                let pos_changed = match node.left {
                    Val::Percent(v) => {
                        !v.is_finite() || (v - target_pct).abs() > PHASE_METER_UPDATE_THRESHOLD
                    }
                    _ => true,
                };
                if pos_changed {
                    node.left = Val::Percent(target_pct);
                }
                if node.margin.left != center_margin {
                    node.margin.left = center_margin;
                }
                if *color != target_color {
                    *color = target_color;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_multiple_phase_meters_drive_their_own_bars_independently() {
        let mut app = App::new();
        app.add_systems(Update, update_phase_meter);

        let bar_a = app
            .world_mut()
            .spawn((
                Node::default(),
                BackgroundColor(Color::BLACK),
                PhaseMeterBar,
            ))
            .id();
        let meter_a = app
            .world_mut()
            .spawn((Node::default(), PhaseMeter { phase_drift: -0.8 }))
            .add_child(bar_a)
            .id();

        let bar_b = app
            .world_mut()
            .spawn((
                Node::default(),
                BackgroundColor(Color::BLACK),
                PhaseMeterBar,
            ))
            .id();
        let meter_b = app
            .world_mut()
            .spawn((Node::default(), PhaseMeter { phase_drift: 0.6 }))
            .add_child(bar_b)
            .id();
        assert_ne!(meter_a, meter_b);

        app.update();

        let Val::Percent(left_a) = app.world().get::<Node>(bar_a).unwrap().left else {
            panic!("bar_a.left must be Val::Percent");
        };
        let Val::Percent(left_b) = app.world().get::<Node>(bar_b).unwrap().left else {
            panic!("bar_b.left must be Val::Percent");
        };
        assert!((left_a - 10.0).abs() < 1e-3);
        assert!((left_b - 80.0).abs() < 1e-3);
        assert_eq!(
            app.world().get::<Node>(bar_a).unwrap().margin.left,
            Val::Px(-PHASE_BAR_HALF_WIDTH_PX)
        );
    }

    #[test]
    fn test_spawn_phase_meter_keeps_grid_lines_inside_unit_percent_range() {
        let mut app = App::new();
        app.add_systems(Startup, |mut commands: Commands| {
            spawn_phase_meter(&mut commands);
        });
        app.update();

        let mut grid_count = 0usize;
        for node in app
            .world_mut()
            .query_filtered::<&Node, With<PhaseMeterGrid>>()
            .iter(app.world())
        {
            let Val::Percent(left) = node.left else {
                panic!("PhaseMeterGrid.left must be Val::Percent");
            };
            assert!(
                (0.0..=FULL_PERCENT).contains(&left),
                "Grid line left {left}% must stay inside [0.0, 100.0]%"
            );
            grid_count += 1;
        }
        assert_eq!(grid_count, (PHASE_GRID_HALF_STEPS * 2 + 1) as usize);
    }
}
