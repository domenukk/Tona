use alloc::vec::Vec;

use serde::{Deserialize, Serialize};

use crate::data_model::automation::CurveType;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct MsegPoint {
    pub time_seconds: f64,
    pub value: f32,
    pub curve: CurveType,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct Mseg {
    pub points: Vec<MsegPoint>,
    pub loop_start_idx: Option<usize>,
    pub loop_end_idx: Option<usize>,
}

impl Mseg {
    #[must_use]
    pub fn evaluate_at(&self, current_time: f64) -> f32 {
        let points = &self.points;
        if points.is_empty() {
            return 0.0;
        }
        if points.len() == 1 {
            return points[0].value;
        }

        let mut t = current_time;

        if let (Some(start_idx), Some(end_idx)) = (self.loop_start_idx, self.loop_end_idx)
            && start_idx < points.len()
            && end_idx < points.len()
            && start_idx < end_idx
        {
            let loop_start_time = points[start_idx].time_seconds;
            let loop_end_time = points[end_idx].time_seconds;
            let loop_duration = loop_end_time - loop_start_time;

            if loop_duration > 0.0 && t >= loop_start_time {
                let past_loop = t - loop_start_time;
                t = loop_start_time + past_loop % loop_duration;
            }
        }

        let mut prev_idx = None;
        let mut next_idx = None;

        for (i, pt) in points.iter().enumerate() {
            if pt.time_seconds <= t {
                prev_idx = Some(i);
            } else {
                next_idx = Some(i);
                break;
            }
        }

        match (prev_idx, next_idx) {
            (Some(p_idx), Some(n_idx)) => {
                let prev = &points[p_idx];
                let next = &points[n_idx];
                let range = next.time_seconds - prev.time_seconds;
                if range <= 0.0 {
                    return next.value;
                }
                let norm_t = ((t - prev.time_seconds) / range) as f32;
                interpolate(prev.value, next.value, norm_t, &prev.curve)
            }
            (Some(p_idx), None) => points[p_idx].value,
            (None, Some(n_idx)) => points[n_idx].value,
            (None, None) => 0.0,
        }
    }
}

#[inline]
#[must_use]
fn interpolate(v1: f32, v2: f32, t: f32, curve: &CurveType) -> f32 {
    crate::dsp::math::interpolate_curve(v1, v2, t, curve)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mseg_evaluate_linear() {
        let mut mseg = Mseg::default();
        mseg.points.push(MsegPoint {
            time_seconds: 0.0,
            value: 0.0,
            curve: CurveType::Linear,
        });
        mseg.points.push(MsegPoint {
            time_seconds: 1.0,
            value: 1.0,
            curve: CurveType::Linear,
        });

        assert_eq!(mseg.evaluate_at(-0.1), 0.0);
        assert_eq!(mseg.evaluate_at(0.0), 0.0);
        assert_eq!(mseg.evaluate_at(0.5), 0.5);
        assert_eq!(mseg.evaluate_at(1.0), 1.0);
        assert_eq!(mseg.evaluate_at(1.5), 1.0);
    }

    #[test]
    fn test_mseg_loop() {
        let mut mseg = Mseg::default();
        mseg.points.push(MsegPoint {
            time_seconds: 0.0,
            value: 0.0,
            curve: CurveType::Linear,
        });
        mseg.points.push(MsegPoint {
            time_seconds: 1.0,
            value: 1.0,
            curve: CurveType::Linear,
        });
        mseg.points.push(MsegPoint {
            time_seconds: 2.0,
            value: 0.0,
            curve: CurveType::Linear,
        });
        mseg.loop_start_idx = Some(1);
        mseg.loop_end_idx = Some(2);

        assert_eq!(mseg.evaluate_at(0.5), 0.5);
        // At 1.0 it's 1.0
        assert_eq!(mseg.evaluate_at(1.0), 1.0);
        // At 1.5 it's 0.5
        assert_eq!(mseg.evaluate_at(1.5), 0.5);
        // At 2.0 it wraps around to 1.0
        assert_eq!(mseg.evaluate_at(2.0), 1.0);
        // At 2.5 it is 0.5 again
        assert_eq!(mseg.evaluate_at(2.5), 0.5);
    }

    #[test]
    fn test_mseg_empty_points_returns_zero() {
        let mseg = Mseg::default();
        assert!((mseg.evaluate_at(0.0) - 0.0).abs() < f32::EPSILON);
        assert!((mseg.evaluate_at(1.0) - 0.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_mseg_single_point_returns_its_value() {
        let mut mseg = Mseg::default();
        mseg.points.push(MsegPoint {
            time_seconds: 0.5,
            value: 0.75,
            curve: CurveType::Linear,
        });

        // Before, at, and after the single point should all return its value
        assert!((mseg.evaluate_at(0.0) - 0.75).abs() < f32::EPSILON);
        assert!((mseg.evaluate_at(0.5) - 0.75).abs() < f32::EPSILON);
        assert!((mseg.evaluate_at(1.0) - 0.75).abs() < f32::EPSILON);
    }

    #[test]
    fn test_mseg_hold_curve_returns_previous_value() {
        let mut mseg = Mseg::default();
        mseg.points.push(MsegPoint {
            time_seconds: 0.0,
            value: 0.0,
            curve: CurveType::Hold,
        });
        mseg.points.push(MsegPoint {
            time_seconds: 1.0,
            value: 1.0,
            curve: CurveType::Linear,
        });

        // Hold should return the previous point's value regardless of position
        assert!((mseg.evaluate_at(0.0) - 0.0).abs() < f32::EPSILON);
        assert!((mseg.evaluate_at(0.5) - 0.0).abs() < f32::EPSILON);
        assert!((mseg.evaluate_at(0.99) - 0.0).abs() < f32::EPSILON);
        assert!((mseg.evaluate_at(1.0) - 1.0).abs() < f32::EPSILON);
    }
}
