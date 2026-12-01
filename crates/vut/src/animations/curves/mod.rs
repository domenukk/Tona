const BOUNCE_SCALE: f32 = 7.5625;
const BOUNCE_DIVISOR: f32 = 2.75;
const BOUNCE_STEP_TWO_OFFSET: f32 = 1.5;
const BOUNCE_STEP_TWO_BIAS: f32 = 0.75;
const BOUNCE_STEP_THREE_THRESHOLD: f32 = 2.5;
const BOUNCE_STEP_THREE_OFFSET: f32 = 2.25;
const BOUNCE_STEP_THREE_BIAS: f32 = 0.9375;
const BOUNCE_STEP_FOUR_OFFSET: f32 = 2.625;
const BOUNCE_STEP_FOUR_BIAS: f32 = 0.984_375;

const EXPO_SLOPE: f32 = 10.0;
const EXPO_IN_OUT_SLOPE: f32 = 20.0;

const BACK_OVERSHOOT_C1: f32 = 1.701_58;
const BACK_IN_OUT_MULTIPLIER: f32 = 1.525;

const ELASTIC_PERIOD_DIVISOR: f32 = 3.0;
const ELASTIC_IN_OUT_PERIOD_DIVISOR: f32 = 4.5;
const ELASTIC_IN_PHASE_SHIFT: f32 = 10.75;
const ELASTIC_OUT_PHASE_SHIFT: f32 = 0.75;
const ELASTIC_IN_OUT_PHASE_SHIFT: f32 = 11.125;

/// Standard easing functions for animations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EaseCurve {
    /// `Linear` variant.
    Linear,
    /// `QuadIn` variant.
    QuadIn,
    /// `QuadOut` variant.
    QuadOut,
    /// `QuadInOut` variant.
    QuadInOut,
    /// `CubicIn` variant.
    CubicIn,
    /// `CubicOut` variant.
    CubicOut,
    /// `CubicInOut` variant.
    CubicInOut,
    /// `SineIn` variant.
    SineIn,
    /// `SineOut` variant.
    SineOut,
    /// `SineInOut` variant.
    SineInOut,
    /// Exponential ease in (slow start, fast finish).
    ExpoIn,
    /// Exponential ease out (fast start, slow finish).
    ExpoOut,
    /// Exponential ease in-out.
    ExpoInOut,
    /// Back ease in (slight overshoot at start).
    BackIn,
    /// Back ease out (slight overshoot at end).
    BackOut,
    /// Back ease in-out.
    BackInOut,
    /// Elastic ease in (spring-like oscillation at start).
    ElasticIn,
    /// Elastic ease out (spring-like oscillation at end).
    ElasticOut,
    /// Elastic ease in-out.
    ElasticInOut,
    /// Bounce ease in (ball bouncing at start).
    BounceIn,
    /// Bounce ease out (ball bouncing at end).
    BounceOut,
    /// Bounce ease in-out.
    BounceInOut,
    /// Custom cubic bezier (like CSS `cubic-bezier()`).
    CubicBezier(f32, f32, f32, f32),
    /// Critically damped analytical spring curve.
    Spring {
        /// Stiffness.
        stiffness: f32,
        /// Damping.
        damping: f32,
    },
}

/// Bounce-out easing helper shared by `BounceOut`, `BounceIn`, and `BounceInOut`.
const fn bounce_out(t: f32) -> f32 {
    if t < 1.0 / BOUNCE_DIVISOR {
        BOUNCE_SCALE * t * t
    } else if t < 2.0 / BOUNCE_DIVISOR {
        let shifted = t - BOUNCE_STEP_TWO_OFFSET / BOUNCE_DIVISOR;
        BOUNCE_SCALE * shifted * shifted + BOUNCE_STEP_TWO_BIAS
    } else if t < BOUNCE_STEP_THREE_THRESHOLD / BOUNCE_DIVISOR {
        let shifted = t - BOUNCE_STEP_THREE_OFFSET / BOUNCE_DIVISOR;
        BOUNCE_SCALE * shifted * shifted + BOUNCE_STEP_THREE_BIAS
    } else {
        let shifted = t - BOUNCE_STEP_FOUR_OFFSET / BOUNCE_DIVISOR;
        BOUNCE_SCALE * shifted * shifted + BOUNCE_STEP_FOUR_BIAS
    }
}

fn eval_expo_in(t: f32) -> f32 {
    if t == 0.0 {
        0.0
    } else if (t - 1.0).abs() < f32::EPSILON {
        1.0
    } else {
        (EXPO_SLOPE * (t - 1.0)).exp2()
    }
}

fn eval_expo_out(t: f32) -> f32 {
    if (t - 1.0).abs() < f32::EPSILON {
        1.0
    } else {
        1.0 - (-EXPO_SLOPE * t).exp2()
    }
}

fn eval_expo_in_out(t: f32) -> f32 {
    if t == 0.0 {
        0.0
    } else if (t - 1.0).abs() < f32::EPSILON {
        1.0
    } else if t < 0.5 {
        (EXPO_IN_OUT_SLOPE * t - EXPO_SLOPE).exp2() * 0.5
    } else {
        (2.0 - (-EXPO_IN_OUT_SLOPE * t + EXPO_SLOPE).exp2()) * 0.5
    }
}

fn eval_back_in_out(t: f32) -> f32 {
    let c2 = BACK_OVERSHOOT_C1 * BACK_IN_OUT_MULTIPLIER;
    if t < 0.5 {
        ((2.0 * t).powi(2) * ((c2 + 1.0) * 2.0 * t - c2)) * 0.5
    } else {
        f32::midpoint(
            (2.0 * t - 2.0).powi(2) * ((c2 + 1.0) * (2.0 * t - 2.0) + c2),
            2.0,
        )
    }
}

fn eval_elastic_in(t: f32) -> f32 {
    if t <= 0.0 {
        0.0
    } else if t >= 1.0 {
        1.0
    } else {
        let c = core::f32::consts::TAU / ELASTIC_PERIOD_DIVISOR;
        -((EXPO_SLOPE * t - EXPO_SLOPE).exp2()
            * ((t * EXPO_SLOPE - ELASTIC_IN_PHASE_SHIFT) * c).sin())
    }
}

fn eval_elastic_out(t: f32) -> f32 {
    if t <= 0.0 {
        0.0
    } else if t >= 1.0 {
        1.0
    } else {
        let c = core::f32::consts::TAU / ELASTIC_PERIOD_DIVISOR;
        (-EXPO_SLOPE * t).exp2() * ((t * EXPO_SLOPE - ELASTIC_OUT_PHASE_SHIFT) * c).sin() + 1.0
    }
}

fn eval_elastic_in_out(t: f32) -> f32 {
    if t <= 0.0 {
        0.0
    } else if t >= 1.0 {
        1.0
    } else {
        let c = core::f32::consts::TAU / ELASTIC_IN_OUT_PERIOD_DIVISOR;
        if t < 0.5 {
            -((EXPO_IN_OUT_SLOPE * t - EXPO_SLOPE).exp2()
                * ((EXPO_IN_OUT_SLOPE * t - ELASTIC_IN_OUT_PHASE_SHIFT) * c).sin())
                * 0.5
        } else {
            ((-EXPO_IN_OUT_SLOPE * t + EXPO_SLOPE).exp2()
                * ((EXPO_IN_OUT_SLOPE * t - ELASTIC_IN_OUT_PHASE_SHIFT) * c).sin())
                * 0.5
                + 1.0
        }
    }
}

fn eval_cubic_bezier(t: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    if !x1.is_finite() || !y1.is_finite() || !x2.is_finite() || !y2.is_finite() {
        return t;
    }
    vut_core::CubicBezier::new(x1, y1, x2, y2).sample(t)
}

impl From<vut_core::EaseCurve> for EaseCurve {
    fn from(c: vut_core::EaseCurve) -> Self {
        match c {
            vut_core::EaseCurve::Linear | vut_core::EaseCurve::Step => Self::Linear,
            vut_core::EaseCurve::QuadIn => Self::QuadIn,
            vut_core::EaseCurve::QuadOut => Self::QuadOut,
            vut_core::EaseCurve::QuadInOut => Self::QuadInOut,
            vut_core::EaseCurve::CubicIn => Self::CubicIn,
            vut_core::EaseCurve::CubicOut => Self::CubicOut,
            vut_core::EaseCurve::CubicInOut => Self::CubicInOut,
            vut_core::EaseCurve::SineInOut => Self::SineInOut,
            vut_core::EaseCurve::BackOut => Self::BackOut,
            vut_core::EaseCurve::ExpoOut => Self::ExpoOut,
            vut_core::EaseCurve::Bezier(b) => Self::CubicBezier(b.x1, b.y1, b.x2, b.y2),
        }
    }
}

fn eval_spring_curve(t: f32, stiffness: f32, damping: f32) -> f32 {
    if t >= 1.0 {
        return 1.0;
    }
    let safe_stiffness = if stiffness.is_finite() {
        stiffness.max(0.0)
    } else {
        0.0
    };
    let safe_damping = if damping.is_finite() {
        damping.max(0.0)
    } else {
        0.0
    };
    let w = safe_stiffness.sqrt();
    let exp_decay = (-safe_damping * t).exp();
    let response = 1.0 - (1.0 + w * t) * exp_decay;
    if response.is_finite() { response } else { t }
}

impl EaseCurve {
    /// Evaluates the easing function for a normalized time `t` in `[0.0, 1.0]`.
    #[must_use]
    pub fn evaluate(&self, t: f32) -> f32 {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            1.0
        };
        match self {
            Self::Linear => t,
            Self::QuadIn => t * t,
            Self::QuadOut => t * (2.0 - t),
            Self::QuadInOut => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    -1.0 + (4.0 - 2.0 * t) * t
                }
            }
            Self::CubicIn => t * t * t,
            Self::CubicOut => {
                let shifted = t - 1.0;
                shifted * shifted * shifted + 1.0
            }
            Self::CubicInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    let shifted = t - 1.0;
                    1.0 + 4.0 * shifted * shifted * shifted
                }
            }
            Self::SineIn => 1.0 - (t * core::f32::consts::FRAC_PI_2).cos(),
            Self::SineOut => (t * core::f32::consts::FRAC_PI_2).sin(),
            Self::SineInOut => 0.5 * (1.0 - (t * core::f32::consts::PI).cos()),
            Self::ExpoIn => eval_expo_in(t),
            Self::ExpoOut => eval_expo_out(t),
            Self::ExpoInOut => eval_expo_in_out(t),
            Self::BackIn => {
                let c3 = BACK_OVERSHOOT_C1 + 1.0;
                c3 * t * t * t - BACK_OVERSHOOT_C1 * t * t
            }
            Self::BackOut => {
                let c3 = BACK_OVERSHOOT_C1 + 1.0;
                1.0 + c3 * (t - 1.0).powi(3) + BACK_OVERSHOOT_C1 * (t - 1.0).powi(2)
            }
            Self::BackInOut => eval_back_in_out(t),
            Self::ElasticIn => eval_elastic_in(t),
            Self::ElasticOut => eval_elastic_out(t),
            Self::ElasticInOut => eval_elastic_in_out(t),
            Self::BounceOut => bounce_out(t),
            Self::BounceIn => 1.0 - bounce_out(1.0 - t),
            Self::BounceInOut => {
                if t < 0.5 {
                    (1.0 - bounce_out(1.0 - 2.0 * t)) * 0.5
                } else {
                    f32::midpoint(1.0, bounce_out(2.0 * t - 1.0))
                }
            }
            Self::CubicBezier(x1, y1, x2, y2) => eval_cubic_bezier(t, *x1, *y1, *x2, *y2),
            Self::Spring { stiffness, damping } => eval_spring_curve(t, *stiffness, *damping),
        }
    }
}
