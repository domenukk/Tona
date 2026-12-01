use bevy::prelude::*;

/// Kill-cut knob threshold below which isolator attenuation reaches `-inf dB`.
const ISOLATOR_KILL_THRESHOLD: f32 = -0.99;
/// Symmetric center-detent deadzone keeping `0.0 dB` unity clean.
const ISOLATOR_CENTER_DEADZONE: f32 = 0.05;
/// Positive boost gain slope in dB at `+1.0`.
const ISOLATOR_BOOST_MAX_DB: f32 = 6.0;
/// Negative cut slope in dB above the full kill threshold.
const ISOLATOR_CUT_SCALE_DB: f32 = 24.0;
/// Lower normalized isolator knob position.
const KNOB_MIN_VAL: f32 = -1.0;
/// Upper normalized isolator knob position.
const KNOB_MAX_VAL: f32 = 1.0;
/// Maximum delta time (seconds) clamped per isolator inertia update step.
const ISOLATOR_MAX_DT_SECS: f32 = 0.05;
/// Frame-rate-independent exponential friction rate (`1/s`) for rotary inertia.
const KNOB_INERTIA_DECAY_RATE: f32 = 8.0;
/// Minimum absolute inertia velocity below which rotary coasting snaps cleanly to `0.0`.
const INERTIA_STOP_EPSILON: f32 = 0.005;
/// Maximum sanitized inertia speed (units/sec).
const MAX_INERTIA_SPEED: f32 = 20.0;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqBand {
    Low,
    Mid,
    High,
}

#[derive(Component, Debug)]
pub struct IsolatorKnob {
    pub band: EqBand,
    pub value: f32,
    pub inertia: f32,
}

impl IsolatorKnob {
    #[must_use]
    pub const fn new(band: EqBand) -> Self {
        Self {
            band,
            value: 0.0,
            inertia: 0.0,
        }
    }

    /// Calculates the isolator EQ gain in dB (`-inf dB` kill at full left, `0.0 dB` unity detent).
    #[must_use]
    pub const fn get_db(&self) -> f32 {
        if !self.value.is_finite() {
            return 0.0;
        }
        let v = self.value.clamp(KNOB_MIN_VAL, KNOB_MAX_VAL);
        if v <= ISOLATOR_KILL_THRESHOLD {
            return f32::NEG_INFINITY;
        }
        if v.abs() < ISOLATOR_CENTER_DEADZONE {
            return 0.0;
        }
        if v > 0.0 {
            v * ISOLATOR_BOOST_MAX_DB
        } else {
            v * ISOLATOR_CUT_SCALE_DB
        }
    }
}

#[derive(Debug)]
pub struct IsolatorKnobPlugin;

impl Plugin for IsolatorKnobPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, apply_knob_inertia);
    }
}

/// Applies `dt`-clamped exponential rotary inertia, zeroing velocity immediately at `[-1.0, 1.0]` stops.
fn apply_knob_inertia(mut query: Query<&mut IsolatorKnob>, time: Res<Time>) {
    if query.is_empty() {
        return;
    }
    let raw_dt = time.delta_secs();
    let safe_dt = if raw_dt.is_finite() {
        raw_dt.clamp(0.0, ISOLATOR_MAX_DT_SECS)
    } else {
        0.0
    };
    let decay = (-KNOB_INERTIA_DECAY_RATE * safe_dt).exp();

    for mut knob in &mut query {
        let val_ok = knob.value.is_finite() && (KNOB_MIN_VAL..=KNOB_MAX_VAL).contains(&knob.value);
        let inertia_ok = knob.inertia.is_finite();
        if !val_ok || !inertia_ok {
            knob.value = if knob.value.is_finite() {
                knob.value.clamp(KNOB_MIN_VAL, KNOB_MAX_VAL)
            } else {
                0.0
            };
            knob.inertia = if inertia_ok {
                knob.inertia.clamp(-MAX_INERTIA_SPEED, MAX_INERTIA_SPEED)
            } else {
                0.0
            };
        }

        if knob.inertia.abs() <= INERTIA_STOP_EPSILON {
            if knob.inertia != 0.0 {
                knob.inertia = 0.0;
            }
            continue;
        }
        if safe_dt == 0.0 {
            continue;
        }

        let clean_inertia = knob.inertia.clamp(-MAX_INERTIA_SPEED, MAX_INERTIA_SPEED);
        let unclamped = knob.value + clean_inertia * safe_dt;
        if unclamped <= KNOB_MIN_VAL {
            knob.value = KNOB_MIN_VAL;
            knob.inertia = 0.0;
        } else if unclamped >= KNOB_MAX_VAL {
            knob.value = KNOB_MAX_VAL;
            knob.inertia = 0.0;
        } else {
            knob.value = unclamped;
            let damped = clean_inertia * decay;
            knob.inertia = if damped.abs() <= INERTIA_STOP_EPSILON {
                0.0
            } else {
                damped
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn test_isolator_knob_guards_nan_and_zeros_inertia_at_end_stops() {
        let nan_knob = IsolatorKnob {
            band: EqBand::Low,
            value: f32::NAN,
            inertia: f32::INFINITY,
        };
        assert_eq!(nan_knob.get_db(), 0.0);

        let mut app = App::new();
        app.insert_resource::<Time>(Time::default());
        app.add_systems(Update, apply_knob_inertia);
        let e = app
            .world_mut()
            .spawn(IsolatorKnob {
                band: EqBand::High,
                value: 0.95,
                inertia: 4.0,
            })
            .id();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(50));
        app.update();

        let k = app.world().get::<IsolatorKnob>(e).unwrap();
        assert_eq!(k.value, KNOB_MAX_VAL);
        assert_eq!(k.inertia, 0.0);
    }

    #[test]
    fn test_slow_frame_clamps_dt_so_inertia_does_not_slam_value() {
        let mut app = App::new();
        app.init_resource::<Time>();
        app.add_systems(Update, apply_knob_inertia);

        let pos_knob = app
            .world_mut()
            .spawn(IsolatorKnob {
                band: EqBand::Mid,
                value: 0.0,
                inertia: 2.0,
            })
            .id();
        let neg_knob = app
            .world_mut()
            .spawn(IsolatorKnob {
                band: EqBand::Low,
                value: 0.0,
                inertia: -2.0,
            })
            .id();

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs(2));
        app.update();

        let pos = app.world().get::<IsolatorKnob>(pos_knob).unwrap();
        let neg = app.world().get::<IsolatorKnob>(neg_knob).unwrap();
        let expected_delta = 2.0 * ISOLATOR_MAX_DT_SECS;
        assert!(
            (pos.value - expected_delta).abs() < 1e-4 && pos.value < KNOB_MAX_VAL,
            "Slow frame must clamp dt to {ISOLATOR_MAX_DT_SECS}s instead of slamming to +1.0, got {}",
            pos.value
        );
        assert!(
            (neg.value + expected_delta).abs() < 1e-4 && neg.value > KNOB_MIN_VAL,
            "Slow frame must clamp dt to {ISOLATOR_MAX_DT_SECS}s instead of slamming to -1.0, got {}",
            neg.value
        );
    }
}
