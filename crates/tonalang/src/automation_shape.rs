//! Automation curve shapes, shared by the runtime automation player and section morphing so a
//! ramp evaluates identically wherever it is planned or played.

use alloc::string::{String, ToString};

use hashbrown::HashMap;

use crate::types::{
    ScheduledEvent,
    constants::{
        CURVE_EXPONENTIAL, CURVE_LINEAR, CURVE_SCURVE, CURVE_STEP, EVENT_AUTOMATE, PARAM_CURVE,
        PARAM_CUTOFF, PARAM_END_BEAT, PARAM_FROM, PARAM_PARAMETER, PARAM_START_BEAT, PARAM_TO,
    },
};

/// Canonical name of [`AutomationShape::Logarithmic`].
pub const CURVE_LOGARITHMIC: &str = "log";
/// Canonical name of [`AutomationShape::Sine`].
pub const CURVE_SINE: &str = "sine";
/// Canonical name of [`AutomationShape::EqualPower`].
pub const CURVE_EQUAL_POWER: &str = "equal_power";
/// Canonical name of [`AutomationShape::EaseIn`].
pub const CURVE_EASE_IN: &str = "ease_in";
/// Canonical name of [`AutomationShape::EaseOut`].
pub const CURVE_EASE_OUT: &str = "ease_out";

/// Decades spanned by the logarithmic shape (`log10(1 + 9p)` maps `0..=1` onto `0..=1`).
const LOG_SHAPE_SPAN: f32 = 9.0;
/// Shortest span used for progress maths, so zero-length snaps never divide by zero.
const MIN_AUTOMATION_SPAN_BEATS: f64 = 0.0001;
/// Start value assumed when an automation event omits `from`.
const DEFAULT_AUTOMATION_FROM: f32 = 200.0;
/// End value assumed when an automation event omits `to`.
const DEFAULT_AUTOMATION_TO: f32 = 2000.0;
/// Span assumed when an automation event omits `end_beat`.
const DEFAULT_AUTOMATION_SPAN_BEATS: f64 = 16.0;
/// Minimum dB threshold below which a dB linear-gain ramp snaps to true silence (`0.0`).
pub const DB_SILENCE_FLOOR: f32 = -80.0;
/// Event parameter marking that a section ramp specified an explicit curve `#tag` (`#smooth`, `#log`, …).
pub const PARAM_EXPLICIT_CURVE: &str = "explicit_curve";
/// Event parameter storing the pre-truncation start value of a split section ramp.
pub const PARAM_ORIG_FROM: &str = "orig_from";
/// Event parameter storing the pre-truncation start beat of a split section ramp.
pub const PARAM_ORIG_START_BEAT: &str = "orig_start_beat";
/// Event parameter storing the pre-truncation target value of a clipped section ramp.
pub const PARAM_ORIG_TO: &str = "orig_to";
/// Event parameter storing the pre-truncation end beat of a clipped section ramp.
pub const PARAM_ORIG_END_BEAT: &str = "orig_end_beat";

/// Pre-split / pre-truncation curve coordinate metadata carried by an `EVENT_AUTOMATE`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RampOriginMetadata {
    /// Positive beat offset `start_beat - orig_start_beat` when split on the left (`right_ev`).
    pub orig_pre_beats: Option<f64>,
    /// Original ramp start value paired with [`Self::orig_pre_beats`].
    pub orig_from: Option<f32>,
    /// Full beat span `orig_end_beat - eff_start_beat` of the un-truncated ramp.
    pub orig_span_beats: Option<f64>,
    /// Original ramp target value paired with [`Self::orig_span_beats`].
    pub orig_to: Option<f32>,
}

/// Extracts optional [`RampOriginMetadata`] carried by a truncated or lane-split `EVENT_AUTOMATE`.
#[must_use]
pub fn extract_ramp_origin_metadata(ev: &ScheduledEvent, start_beat: f64) -> RampOriginMetadata {
    let orig_start = ev
        .params
        .get(PARAM_ORIG_START_BEAT)
        .and_then(serde_json::Value::as_f64);
    let orig_pre_beats = orig_start.map(|os| (start_beat - os).max(0.0));
    let eff_start = orig_start.unwrap_or(start_beat);
    let orig_from = ev
        .params
        .get(PARAM_ORIG_FROM)
        .and_then(serde_json::Value::as_f64)
        .map(|v| v as f32);
    let orig_span_beats = ev
        .params
        .get(PARAM_ORIG_END_BEAT)
        .and_then(serde_json::Value::as_f64)
        .map(|orig_end| (orig_end - eff_start).max(0.0));
    let orig_to = ev
        .params
        .get(PARAM_ORIG_TO)
        .and_then(serde_json::Value::as_f64)
        .map(|v| v as f32);
    RampOriginMetadata {
        orig_pre_beats,
        orig_from,
        orig_span_beats,
        orig_to,
    }
}

/// Extracts optional `(orig_span_beats, orig_to)` metadata carried by a truncated `EVENT_AUTOMATE`.
#[must_use]
pub fn extract_truncated_ramp_origin(
    ev: &ScheduledEvent,
    start_beat: f64,
) -> (Option<f64>, Option<f32>) {
    let meta = extract_ramp_origin_metadata(ev, start_beat);
    (meta.orig_span_beats, meta.orig_to)
}

/// Converts an interpolated dB value on a linear-gain parameter ramp into linear amplitude.
#[must_use]
pub fn db_ramp_value_to_linear(db_val: f32) -> f32 {
    if db_val <= DB_SILENCE_FLOOR {
        0.0
    } else {
        audio_engine::fast_math::db_to_linear(db_val)
    }
}

/// Progress (`0..=1`) of a span `[start_beat, end_beat]` at `beat`.
#[must_use]
pub fn span_progress(start_beat: f64, end_beat: f64, beat: f64) -> f32 {
    let span = (end_beat - start_beat).max(MIN_AUTOMATION_SPAN_BEATS);
    ((beat - start_beat) / span).clamp(0.0, 1.0) as f32
}

/// Event parameter key carrying an explicit interpolation unit (`"db"`, `"hz"`).
const PARAM_UNIT_KEY: &str = "unit";
/// Explicit log-Hz / per-octave ratio unit tag on scheduled `automate` events.
const UNIT_HZ_TAG: &str = "hz";

/// How an automation moves from its start value to its end value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomationShape {
    /// Straight line; frequency parameters (`cutoff`) sweep evenly per octave instead.
    Linear,
    /// Constant ratio per beat (even per octave); linear when a bound is not positive.
    Exponential,
    /// Fast start, slow finish.
    Logarithmic,
    /// Half-cosine ease in and out.
    Sine,
    /// Constant-power quarter-sine (`sin(t * pi / 2)`) fade/ramp curve (`#equal_power`).
    EqualPower,
    /// Smoothstep (`3p² − 2p³`) ease in and out.
    SCurve,
    /// Quadratic slow start.
    EaseIn,
    /// Quadratic slow finish.
    EaseOut,
    /// Holds the start value, jumps to the end value at the end.
    Step,
    /// Straight line in log-Hz / per-octave space (`unit == "hz"` on non-frequency leaf names).
    LogHzLinear,
    /// Constant ratio per beat with explicit `"unit": "hz"` round-trip preservation.
    LogHzExponential,
    /// Fast start, slow finish in log-Hz / per-octave space.
    LogHzLogarithmic,
    /// Half-cosine ease in and out in log-Hz / per-octave space.
    LogHzSine,
    /// Constant-power quarter-sine in log-Hz / per-octave space.
    LogHzEqualPower,
    /// Smoothstep (`3p² − 2p³`) ease in and out in log-Hz / per-octave space.
    LogHzSCurve,
    /// Quadratic slow start in log-Hz / per-octave space.
    LogHzEaseIn,
    /// Quadratic slow finish in log-Hz / per-octave space.
    LogHzEaseOut,
    /// Step hold/jump with explicit `"unit": "hz"` round-trip preservation.
    LogHzStep,
}

impl AutomationShape {
    /// Parses a curve name as written in scripts (`#exp`, `"scurve"`, …).
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        let lower = name.trim().trim_start_matches('#').to_ascii_lowercase();
        let shape = match lower.as_str() {
            "linear" | "lin" => Self::Linear,
            "exp" | "exponential" => Self::Exponential,
            "log" | "logarithmic" => Self::Logarithmic,
            "sin" | "sine" | "sinelfo" | "sine_lfo" => Self::Sine,
            "equal_power" | "equalpower" | "eq_power" | "eqpower" => Self::EqualPower,
            "ease" | "smooth" | "scurve" | "s_curve" | "s-curve" | "smoothstep" => Self::SCurve,
            "ease_in" | "easein" => Self::EaseIn,
            "ease_out" | "easeout" => Self::EaseOut,
            "step" | "hold" | "holdstep" | "hold_step" | "instant" => Self::Step,
            _ => return None,
        };
        Some(shape)
    }

    /// Parses a curve name into an [`AutomationShape`], defaulting to [`Self::SCurve`] (`#smooth`)
    /// when `name` is empty or unrecognized.
    #[must_use]
    pub fn from_curve_name(name: &str) -> Self {
        Self::parse(name).unwrap_or(Self::SCurve)
    }

    /// Canonical curve name written into scheduled automation events.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Linear | Self::LogHzLinear => CURVE_LINEAR,
            Self::Exponential | Self::LogHzExponential => CURVE_EXPONENTIAL,
            Self::Logarithmic | Self::LogHzLogarithmic => CURVE_LOGARITHMIC,
            Self::Sine | Self::LogHzSine => CURVE_SINE,
            Self::EqualPower | Self::LogHzEqualPower => CURVE_EQUAL_POWER,
            Self::SCurve | Self::LogHzSCurve => CURVE_SCURVE,
            Self::EaseIn | Self::LogHzEaseIn => CURVE_EASE_IN,
            Self::EaseOut | Self::LogHzEaseOut => CURVE_EASE_OUT,
            Self::Step | Self::LogHzStep => CURVE_STEP,
        }
    }

    /// Promotes this curve shape to interpolate geometrically per octave even when its parameter
    /// leaf name is not in [`is_frequency_parameter`] (e.g. `PolySynth` semitone ratio sweeps).
    #[must_use]
    pub const fn into_log_hz(self) -> Self {
        match self {
            Self::Linear | Self::LogHzLinear => Self::LogHzLinear,
            Self::Exponential | Self::LogHzExponential => Self::LogHzExponential,
            Self::Logarithmic | Self::LogHzLogarithmic => Self::LogHzLogarithmic,
            Self::Sine | Self::LogHzSine => Self::LogHzSine,
            Self::EqualPower | Self::LogHzEqualPower => Self::LogHzEqualPower,
            Self::SCurve | Self::LogHzSCurve => Self::LogHzSCurve,
            Self::EaseIn | Self::LogHzEaseIn => Self::LogHzEaseIn,
            Self::EaseOut | Self::LogHzEaseOut => Self::LogHzEaseOut,
            Self::Step | Self::LogHzStep => Self::LogHzStep,
        }
    }

    /// True when this shape carries an explicit `"unit": "hz"` log-Hz override.
    #[must_use]
    pub const fn is_log_hz_override(self) -> bool {
        matches!(
            self,
            Self::LogHzLinear
                | Self::LogHzExponential
                | Self::LogHzLogarithmic
                | Self::LogHzSine
                | Self::LogHzEqualPower
                | Self::LogHzSCurve
                | Self::LogHzEaseIn
                | Self::LogHzEaseOut
                | Self::LogHzStep
        )
    }

    /// Evaluates a dB-space ramp from `from_db` to `to_db` at `progress` (`0..=1`), returning
    /// the interpolated value in dB (e.g. cubic in dB for [`Self::Exponential`]).
    #[must_use]
    pub fn db_value_at(self, from_db: f32, to_db: f32, progress: f32) -> f32 {
        let p = progress.clamp(0.0, 1.0);
        let interp_db = |shaped: f32| from_db + (to_db - from_db) * shaped;
        match self {
            Self::Linear | Self::LogHzLinear => interp_db(p),
            Self::Exponential | Self::LogHzExponential => interp_db(p * p * p),
            Self::Logarithmic | Self::LogHzLogarithmic => {
                interp_db((1.0 + LOG_SHAPE_SPAN * p).log10())
            }
            Self::Sine | Self::LogHzSine => {
                interp_db((1.0 - (p * core::f32::consts::PI).cos()) * 0.5)
            }
            Self::EqualPower | Self::LogHzEqualPower => {
                interp_db((p * core::f32::consts::FRAC_PI_2).sin())
            }
            Self::SCurve | Self::LogHzSCurve => interp_db(p * p * (3.0 - 2.0 * p)),
            Self::EaseIn | Self::LogHzEaseIn => interp_db(p * p),
            Self::EaseOut | Self::LogHzEaseOut => interp_db(1.0 - (1.0 - p) * (1.0 - p)),
            Self::Step | Self::LogHzStep => {
                if p >= 1.0 {
                    to_db
                } else {
                    from_db
                }
            }
        }
    }

    /// Evaluates a dB-space ramp from `from_db` to `to_db` at `progress` (`0..=1`) and converts
    /// the interpolated dB value to linear amplitude (`10^(dB / 20)`).
    #[must_use]
    pub fn value_at_db_linear_gain(self, from_db: f32, to_db: f32, progress: f32) -> f32 {
        db_ramp_value_to_linear(self.db_value_at(from_db, to_db, progress))
    }

    /// Value of an automation of `parameter` from `from` to `to` at `progress` (`0..=1`),
    /// optionally forcing per-octave log-Hz interpolation via `force_log_hz`.
    #[must_use]
    pub fn value_at_with_log_hz(
        self,
        from: f32,
        to: f32,
        progress: f32,
        parameter: &str,
        force_log_hz: bool,
    ) -> f32 {
        let p = progress.clamp(0.0, 1.0);
        let geometric = from > 0.0 && to > 0.0;
        let is_freq =
            force_log_hz || self.is_log_hz_override() || is_frequency_parameter(parameter);
        let is_exp = matches!(self, Self::Exponential | Self::LogHzExponential);
        let interp = |shaped: f32| {
            if geometric && (is_freq || is_exp) {
                from * (to / from).powf(shaped)
            } else {
                from + (to - from) * shaped
            }
        };
        match self {
            Self::Linear | Self::LogHzLinear => interp(p),
            Self::Exponential | Self::LogHzExponential => {
                if is_freq && geometric {
                    interp(p * p)
                } else if geometric {
                    interp(p)
                } else {
                    interp(p * p * p)
                }
            }
            Self::Logarithmic | Self::LogHzLogarithmic => {
                interp((1.0 + LOG_SHAPE_SPAN * p).log10())
            }
            Self::Sine | Self::LogHzSine => interp((1.0 - (p * core::f32::consts::PI).cos()) * 0.5),
            Self::EqualPower | Self::LogHzEqualPower => {
                interp((p * core::f32::consts::FRAC_PI_2).sin())
            }
            Self::SCurve | Self::LogHzSCurve => interp(p * p * (3.0 - 2.0 * p)),
            Self::EaseIn | Self::LogHzEaseIn => interp(p * p),
            Self::EaseOut | Self::LogHzEaseOut => interp(1.0 - (1.0 - p) * (1.0 - p)),
            Self::Step | Self::LogHzStep => {
                if p >= 1.0 {
                    to
                } else {
                    from
                }
            }
        }
    }

    /// Value of an automation of `parameter` from `from` to `to` at `progress` (`0..=1`).
    #[must_use]
    pub fn value_at(self, from: f32, to: f32, progress: f32, parameter: &str) -> f32 {
        self.value_at_with_log_hz(from, to, progress, parameter, false)
    }
}

/// True when `parameter`'s leaf name intrinsically sweeps in frequency (`Hz`) space.
#[must_use]
pub fn is_frequency_parameter(parameter: &str) -> bool {
    let trimmed = parameter.trim();
    let leaf = trimmed.rsplit('.').next().unwrap_or(trimmed);
    matches!(
        leaf.to_ascii_lowercase().as_str(),
        "cutoff"
            | "cut"
            | "lpf"
            | "hpf"
            | "lpf_cutoff"
            | "hpf_cutoff"
            | "freq"
            | "frequency"
            | "rate"
            | "center"
            | "low_freq"
            | "mid_freq"
            | "high_freq"
    )
}

/// One scheduled parameter ramp, decoded from (and encodable back into) an `automate` event.
#[derive(Debug, Clone, PartialEq)]
pub struct AutomationSegment {
    /// Node the ramp drives.
    pub target_id: String,
    /// Parameter name as written in the script.
    pub parameter: String,
    /// Value at `start_beat`.
    pub from: f32,
    /// Value at `end_beat` (held afterwards).
    pub to: f32,
    /// Beat the ramp starts.
    pub start_beat: f64,
    /// Beat the ramp reaches `to`.
    pub end_beat: f64,
    /// Ramp shape.
    pub shape: AutomationShape,
}

impl AutomationSegment {
    /// Decodes an `automate` event; `None` for any other event type. Unknown curve names are
    /// reported and played linearly.
    #[must_use]
    pub fn from_event(ev: &ScheduledEvent) -> Option<Self> {
        if ev.event_type != EVENT_AUTOMATE {
            return None;
        }
        let number = |key: &str| ev.params.get(key).and_then(serde_json::Value::as_f64);
        let parameter = ev
            .params
            .get(PARAM_PARAMETER)
            .and_then(serde_json::Value::as_str)
            .unwrap_or(PARAM_CUTOFF)
            .to_string();
        let start_beat = number(PARAM_START_BEAT).unwrap_or(ev.time_in_beats);
        let base_shape = match ev
            .params
            .get(PARAM_CURVE)
            .and_then(serde_json::Value::as_str)
        {
            None => AutomationShape::Linear,
            Some(name) => {
                if let Some(parsed) = AutomationShape::parse(name) {
                    parsed
                } else {
                    #[cfg(feature = "std")]
                    std::eprintln!(
                        "[automation] unknown curve '{name}' on {}.{parameter}; using linear",
                        ev.target_id
                    );
                    AutomationShape::Linear
                }
            }
        };
        let unit_is_hz = ev
            .params
            .get(PARAM_UNIT_KEY)
            .and_then(serde_json::Value::as_str)
            .is_some_and(|u| u.eq_ignore_ascii_case(UNIT_HZ_TAG));
        let shape = if unit_is_hz && !is_frequency_parameter(&parameter) {
            base_shape.into_log_hz()
        } else {
            base_shape
        };
        Some(Self {
            target_id: ev.target_id.clone(),
            from: number(PARAM_FROM).map_or(DEFAULT_AUTOMATION_FROM, |v| v as f32),
            to: number(PARAM_TO).map_or(DEFAULT_AUTOMATION_TO, |v| v as f32),
            end_beat: number(PARAM_END_BEAT).unwrap_or(start_beat + DEFAULT_AUTOMATION_SPAN_BEATS),
            start_beat,
            parameter,
            shape,
        })
    }

    /// True when this segment interpolates geometrically per octave (`LogHz`).
    #[must_use]
    pub fn is_log_hz(&self) -> bool {
        self.shape.is_log_hz_override() || is_frequency_parameter(&self.parameter)
    }

    /// Encodes the segment as an `automate` event scheduled at its start beat.
    #[must_use]
    pub fn to_event(&self) -> ScheduledEvent {
        let mut params = HashMap::new();
        params.insert(
            PARAM_PARAMETER.to_string(),
            serde_json::Value::from(self.parameter.as_str()),
        );
        params.insert(PARAM_FROM.to_string(), serde_json::Value::from(self.from));
        params.insert(PARAM_TO.to_string(), serde_json::Value::from(self.to));
        params.insert(
            PARAM_START_BEAT.to_string(),
            serde_json::Value::from(self.start_beat),
        );
        params.insert(
            PARAM_END_BEAT.to_string(),
            serde_json::Value::from(self.end_beat),
        );
        params.insert(
            PARAM_CURVE.to_string(),
            serde_json::Value::from(self.shape.name()),
        );
        if self.shape.is_log_hz_override() && !is_frequency_parameter(&self.parameter) {
            params.insert(
                PARAM_UNIT_KEY.to_string(),
                serde_json::Value::from(UNIT_HZ_TAG),
            );
        }
        ScheduledEvent {
            time_in_beats: self.start_beat,
            target_id: self.target_id.clone(),
            event_type: EVENT_AUTOMATE.to_string(),
            params,
            source_spans: alloc::vec::Vec::new(),
        }
    }

    /// Value the segment produces at `beat` (holds its endpoints outside its span).
    #[must_use]
    pub fn value_at_beat(&self, beat: f64) -> f32 {
        let progress = span_progress(self.start_beat, self.end_beat, beat);
        self.shape.value_at_with_log_hz(
            self.from,
            self.to,
            progress,
            &self.parameter,
            self.is_log_hz(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f32 = 1e-4;
    const ALL_SHAPES: [AutomationShape; 9] = [
        AutomationShape::Linear,
        AutomationShape::Exponential,
        AutomationShape::Logarithmic,
        AutomationShape::Sine,
        AutomationShape::EqualPower,
        AutomationShape::SCurve,
        AutomationShape::EaseIn,
        AutomationShape::EaseOut,
        AutomationShape::Step,
    ];

    #[test]
    fn every_shape_round_trips_through_its_name_and_hits_its_endpoints() {
        for shape in ALL_SHAPES {
            assert_eq!(AutomationShape::parse(shape.name()), Some(shape));
            assert!((shape.value_at(2.0, 8.0, 0.0, "gain") - 2.0).abs() < TOLERANCE);
            assert!((shape.value_at(2.0, 8.0, 1.0, "gain") - 8.0).abs() < TOLERANCE);
        }
        assert_eq!(
            AutomationShape::parse("#smooth"),
            Some(AutomationShape::SCurve)
        );
        assert_eq!(AutomationShape::parse("wobble"), None);
    }

    #[test]
    fn cutoff_sweeps_per_octave_while_other_parameters_move_linearly() {
        const HALF: f32 = 0.5;
        let cutoff_mid = AutomationShape::Linear.value_at(200.0, 800.0, HALF, PARAM_CUTOFF);
        assert!((cutoff_mid - 400.0).abs() < TOLERANCE);
        let gain_mid = AutomationShape::Linear.value_at(200.0, 800.0, HALF, "gain");
        assert!((gain_mid - 500.0).abs() < TOLERANCE);
        let s_mid = AutomationShape::SCurve.value_at(0.0, 1.0, HALF, "gain");
        assert!((s_mid - HALF).abs() < TOLERANCE);
    }

    #[test]
    fn segments_round_trip_through_automate_events() {
        let segment = AutomationSegment {
            target_id: "lead_filter".to_string(),
            parameter: PARAM_CUTOFF.to_string(),
            from: 400.0,
            to: 3200.0,
            start_beat: 8.0,
            end_beat: 24.0,
            shape: AutomationShape::Exponential,
        };
        let decoded = AutomationSegment::from_event(&segment.to_event());
        assert_eq!(decoded.as_ref(), Some(&segment));
        let quarter = segment.value_at_beat(12.0);
        let lin_quarter = AutomationShape::Linear.value_at(400.0, 3200.0, 0.25, PARAM_CUTOFF);
        assert!((quarter - 400.0 * 8.0_f32.powf(0.25 * 0.25)).abs() < 0.01);
        assert!(quarter < lin_quarter);
        assert!((segment.value_at_beat(0.0) - 400.0).abs() < TOLERANCE);
        assert!((segment.value_at_beat(99.0) - 3200.0).abs() < TOLERANCE);
    }

    #[test]
    fn positive_db_exponential_db_value_at_is_cubic_in_db() {
        const FROM_DB: f32 = 1.0;
        const TO_DB: f32 = 12.0;
        const Q1: f32 = 0.25;
        const Q3: f32 = 0.75;
        const EXP_Q1_DB: f32 = 1.171_875;
        const EXP_Q3_DB: f32 = 5.640_625;
        let q1_db = AutomationShape::Exponential.db_value_at(FROM_DB, TO_DB, Q1);
        let q3_db = AutomationShape::Exponential.db_value_at(FROM_DB, TO_DB, Q3);
        assert!((q1_db - EXP_Q1_DB).abs() < TOLERANCE);
        assert!((q3_db - EXP_Q3_DB).abs() < TOLERANCE);
    }
}
