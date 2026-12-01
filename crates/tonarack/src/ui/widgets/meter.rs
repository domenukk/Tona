use bevy::prelude::*;

use crate::ui::theme::Theme;

/// Minimum change in meter percentage before updating layout (avoids Taffy thrashing).
const METER_UPDATE_THRESHOLD: f32 = 0.5;
/// Minimum non-zero dB span required to normalize a level meter safely.
const MIN_DB_SPAN: f32 = 1e-4;
/// Default fallback minimum dB for non-finite inputs.
const DEFAULT_MIN_DB: f32 = -60.0;
/// Full percentage fill.
const FULL_PERCENT: f32 = 100.0;
/// Outer margin around the level meter in pixels.
const METER_MARGIN_PX: f32 = 5.0;
/// Label font size in pixels.
const METER_LABEL_FONT_PX: f32 = 10.0;
/// Meter bar width in pixels.
const METER_WIDTH_PX: f32 = 10.0;
/// Meter bar height in pixels.
const METER_HEIGHT_PX: f32 = 80.0;
/// Corner radius of the meter track in pixels.
const METER_RADIUS_PX: f32 = 2.0;
/// dB threshold transitioning from studio green to warm amber.
const METER_WARN_DB: f32 = -6.0;
/// dB threshold transitioning from warm amber to soft clip coral.
const METER_CLIP_DB: f32 = 0.0;
/// Subtle dark inset background for the meter track.
const METER_TRACK_BG: Color = Color::srgb(0.06, 0.065, 0.08);
/// Warm amber caution zone color.
const METER_AMBER: Color = Color::srgb(0.95, 0.72, 0.24);
/// Soft studio coral clip indicator color.
const METER_CORAL: Color = Color::srgb(0.92, 0.36, 0.32);

/// Component for a level meter.
#[derive(Component, Debug, Clone)]
pub struct LevelMeter {
    /// Parameter name to track for the level.
    pub param_name: String,
    /// Minimum dB value.
    pub min_db: f32,
    /// Maximum dB value.
    pub max_db: f32,
    /// Current dB value.
    pub current_db: f32,
}

/// Component marker for the visual bar of a meter.
#[derive(Component, Debug)]
pub struct MeterBar;

/// Spawns a level meter widget.
pub fn spawn_level_meter(
    commands: &mut Commands,
    parent: Entity,
    label: &str,
    param_name: &str,
    min_db: f32,
    max_db: f32,
) {
    let safe_min = if min_db.is_finite() {
        min_db
    } else {
        DEFAULT_MIN_DB
    };
    let safe_max = if max_db.is_finite() && max_db > safe_min + MIN_DB_SPAN {
        max_db
    } else {
        0.0
    };
    let container = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                margin: UiRect::all(Val::Px(METER_MARGIN_PX)),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .id();
    commands.entity(parent).add_child(container);
    commands.entity(container).with_children(|mc| {
        mc.spawn((
            Text::new(label.to_string()),
            TextFont {
                font_size: bevy::text::FontSize::Px(METER_LABEL_FONT_PX),
                ..default()
            },
            TextColor(Theme::TEXT_SECONDARY),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ));

        mc.spawn((
            Node {
                width: Val::Px(METER_WIDTH_PX),
                height: Val::Px(METER_HEIGHT_PX),
                flex_direction: FlexDirection::ColumnReverse,
                border_radius: BorderRadius::all(Val::Px(METER_RADIUS_PX)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(METER_TRACK_BG),
            LevelMeter {
                param_name: param_name.to_string(),
                min_db: safe_min,
                max_db: safe_max,
                current_db: safe_min,
            },
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|bc| {
            bc.spawn((
                Node {
                    width: Val::Percent(FULL_PERCENT),
                    height: Val::Percent(0.0),
                    ..default()
                },
                BackgroundColor(Theme::TE_GREEN),
                MeterBar,
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ));
        });
    });
}

/// Computes the normalized meter fill percentage (`0.0..=100.0`).
///
/// Returns `0.0` for degenerate (`min_db >= max_db`) or non-finite dB values to avoid `NaN`.
#[must_use]
pub const fn compute_meter_percent(meter: &LevelMeter) -> f32 {
    if !meter.min_db.is_finite() || !meter.max_db.is_finite() || !meter.current_db.is_finite() {
        return 0.0;
    }
    let range = meter.max_db - meter.min_db;
    if !range.is_finite() || range <= MIN_DB_SPAN {
        return 0.0;
    }
    ((meter.current_db - meter.min_db) / range).clamp(0.0, 1.0) * FULL_PERCENT
}

/// Updates meter bar height and warm studio color only when `LevelMeter` changes.
pub fn update_meter_visuals(
    meters: Query<(&LevelMeter, &Children), Changed<LevelMeter>>,
    mut bars: Query<(&mut Node, &mut BackgroundColor), With<MeterBar>>,
) {
    for (meter, children) in &meters {
        let target_pct = compute_meter_percent(meter);
        let safe_db = if meter.current_db.is_finite() {
            meter.current_db
        } else {
            f32::NEG_INFINITY
        };
        let target_color = if safe_db > METER_CLIP_DB {
            METER_CORAL
        } else if safe_db > METER_WARN_DB {
            METER_AMBER
        } else {
            Theme::TE_GREEN
        };

        for &child in children {
            if let Ok((mut node, mut color)) = bars.get_mut(child) {
                let needs_height = match node.height {
                    Val::Percent(cur) => {
                        !cur.is_finite() || (cur - target_pct).abs() > METER_UPDATE_THRESHOLD
                    }
                    _ => true,
                };
                if needs_height {
                    node.height = Val::Percent(target_pct);
                }
                if color.0 != target_color {
                    color.0 = target_color;
                }
            }
        }
    }
}

/// Plugin to manage level meters.
#[derive(Debug)]
pub struct MeterPlugin;

impl Plugin for MeterPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, update_meter_visuals);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_degenerate_meter_range_and_nan_avoid_nan() {
        let degenerate = LevelMeter {
            param_name: "level".to_string(),
            min_db: -12.0,
            max_db: -12.0,
            current_db: -12.0,
        };
        let pct = compute_meter_percent(&degenerate);
        assert!(pct.is_finite());
        assert_eq!(pct, 0.0);

        let nan_val = LevelMeter {
            param_name: "level".to_string(),
            min_db: -60.0,
            max_db: 0.0,
            current_db: f32::NAN,
        };
        assert_eq!(compute_meter_percent(&nan_val), 0.0);

        let mut app = App::new();
        app.add_systems(Update, update_meter_visuals);
        let mut bar_entity = Entity::PLACEHOLDER;
        app.world_mut()
            .spawn((Node::default(), degenerate))
            .with_children(|p| {
                bar_entity = p
                    .spawn((
                        Node {
                            height: Val::Percent(50.0),
                            ..default()
                        },
                        BackgroundColor::default(),
                        MeterBar,
                    ))
                    .id();
            });

        app.update();

        let bar_node = app.world().get::<Node>(bar_entity).unwrap();
        assert_eq!(bar_node.height, Val::Percent(0.0));
    }

    #[test]
    fn test_normal_meter_range_maps_midpoint_to_50_percent() {
        let meter = LevelMeter {
            param_name: "level".to_string(),
            min_db: -60.0,
            max_db: 0.0,
            current_db: -30.0,
        };
        assert!((compute_meter_percent(&meter) - 50.0).abs() < 1e-4);
    }
}
