use alloc::vec::Vec;

use serde::{Deserialize, Serialize};

/// Sub-block interval for Bezier interpolation in `evaluate_block`.
/// The expensive Newton-Raphson solver runs only at these boundaries;
/// intermediate samples are linearly interpolated.
const BEZIER_SUB_BLOCK_SIZE: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum AutomationMode {
    #[default]
    Read,
    Touch,
    Latch,
    Write,
}

/// Default lock-free ring buffer capacity for recorded real-time automation points.
pub const DEFAULT_AUTOMATION_RECORD_CAPACITY: usize =
    if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
        256
    } else {
        4096
    };

/// Single parameter automation point captured on the real-time audio thread.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RecordedAutomationPoint {
    /// Target graph node ID.
    pub node_id: crate::graph::NodeId,
    /// Node-local parameter index.
    pub param_index: u16,
    /// Musical timeline beat position at capture time.
    pub beat: f64,
    /// Recorded parameter value.
    pub value: f32,
    /// Marks the release boundary of a touch/latch gesture (`EndGesture` or transport stop).
    pub gesture_end: bool,
}

/// Per-parameter live recording gesture and latch state stored on the audio thread.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ParamAutomationState {
    /// `true` while a user gesture (`BeginGesture`..`EndGesture`) is actively held.
    pub gesture_active: bool,
    /// `true` when `Latch` mode has captured a value and holds override until transport stops.
    pub latched: bool,
    /// Last explicitly set or sampled parameter value for `Touch`/`Latch`/`Write` recording.
    pub held_value: f32,
    /// Whether `held_value` has been initialized from a gesture or parameter edit.
    pub has_held_value: bool,
}

/// Lock-free SPSC ring-buffer recorder capturing real-time automation points without RT allocation.
#[derive(Debug)]
pub struct AutomationRecorder {
    producer: crate::graph::SendProducer<RecordedAutomationPoint>,
    consumer: Option<crate::graph::SendConsumer<RecordedAutomationPoint>>,
    dropped_points: u64,
}

// SAFETY: `AutomationRecorder` accesses its SPSC producer/consumer strictly through `&mut self`
// on the owning audio thread (or transfers sole ownership of the consumer via `take_consumer`),
// so no concurrent unsynchronized shared references occur.
unsafe impl Sync for AutomationRecorder {}

impl Default for AutomationRecorder {
    fn default() -> Self {
        Self::new(DEFAULT_AUTOMATION_RECORD_CAPACITY)
    }
}

impl AutomationRecorder {
    /// Creates a new lock-free [`AutomationRecorder`] with capacity for `capacity` points.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let (producer, consumer) = rtrb::RingBuffer::new(capacity.max(1));
        Self {
            producer: crate::graph::SendProducer(producer),
            consumer: Some(crate::graph::SendConsumer(consumer)),
            dropped_points: 0,
        }
    }

    /// Pushes a captured automation point from the real-time thread without allocating.
    ///
    /// Returns `true` if queued, or `false` if the ring buffer is full (incrementing `dropped_points`).
    pub fn push_point(&mut self, point: RecordedAutomationPoint) -> bool {
        match self.producer.push(point) {
            Ok(()) => true,
            Err(err) => {
                self.dropped_points = self.dropped_points.saturating_add(1);
                crate::logging::debug!(
                    "AutomationRecorder ring buffer full, dropped point: {err:?}"
                );
                false
            }
        }
    }

    /// Transfers ownership of the SPSC consumer to the UI or host thread.
    #[must_use]
    pub const fn take_consumer(
        &mut self,
    ) -> Option<crate::graph::SendConsumer<RecordedAutomationPoint>> {
        self.consumer.take()
    }

    /// Drains all currently queued points when the consumer has not been taken externally.
    #[must_use]
    pub fn drain_points(&mut self) -> Vec<RecordedAutomationPoint> {
        let mut drained = Vec::new();
        if let Some(consumer) = self.consumer.as_mut() {
            while let Ok(point) = consumer.pop() {
                drained.push(point);
            }
        }
        drained
    }

    /// Returns the number of points queued for consumption if the internal consumer is still held.
    #[must_use]
    pub fn pending_points(&self) -> usize {
        self.consumer.as_ref().map_or(0, |c| c.slots())
    }

    /// Returns the cumulative number of points dropped due to ring-buffer saturation.
    #[inline]
    #[must_use]
    pub const fn dropped_points(&self) -> u64 {
        self.dropped_points
    }
}

/// Number of Newton-Raphson iterations for Bezier `t -> x` root finding in pure `f32`.
const BEZIER_NEWTON_ITERATIONS: u32 = 8;
/// Derivative floor stopping Newton-Raphson when Bezier slope approaches zero.
const BEZIER_DERIVATIVE_EPS: f32 = 1e-6;
/// Exponential curve shaping factor matching `dsp::math::interpolate_curve`.
const EXPONENTIAL_CURVE_FACTOR: f32 = 2.0;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum CurveType {
    #[default]
    Linear,
    Exponential,
    Hold,
    Bezier {
        control_x1: f64,
        control_y1: f64,
        control_x2: f64,
        control_y2: f64,
    },
}

impl PartialEq for CurveType {
    fn eq(&self, other: &Self) -> bool {
        use crate::fast_math::f64_eq_soft_free;
        match (*self, *other) {
            (Self::Linear, Self::Linear)
            | (Self::Exponential, Self::Exponential)
            | (Self::Hold, Self::Hold) => true,
            (
                Self::Bezier {
                    control_x1: ax1,
                    control_y1: ay1,
                    control_x2: ax2,
                    control_y2: ay2,
                },
                Self::Bezier {
                    control_x1: bx1,
                    control_y1: by1,
                    control_x2: bx2,
                    control_y2: by2,
                },
            ) => {
                f64_eq_soft_free(ax1, bx1)
                    && f64_eq_soft_free(ay1, by1)
                    && f64_eq_soft_free(ax2, bx2)
                    && f64_eq_soft_free(ay2, by2)
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct AutomationPoint<T> {
    pub position_beats: f64,
    pub value: T,
    pub curve: CurveType,
}

impl<T: PartialEq> PartialEq for AutomationPoint<T> {
    fn eq(&self, other: &Self) -> bool {
        crate::fast_math::f64_eq_soft_free(self.position_beats, other.position_beats)
            && self.value == other.value
            && self.curve == other.curve
    }
}

/// A lane of automation points, supporting arbitrary spline-based segments and optional looping.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct AutomationLane<T> {
    /// The control points in the automation lane.
    pub points: Vec<AutomationPoint<T>>,
    /// Optional index of the start of the loop segment.
    #[serde(default)]
    pub loop_start_idx: Option<usize>,
    /// Optional index of the end of the loop segment.
    #[serde(default)]
    pub loop_end_idx: Option<usize>,
}

impl<T> Default for AutomationLane<T> {
    fn default() -> Self {
        Self {
            points: Vec::new(),
            loop_start_idx: None,
            loop_end_idx: None,
        }
    }
}

// Implement evaluation specifically for f32 since that's what we use for Audio Params
impl AutomationLane<f32> {
    #[must_use]
    pub fn evaluate_at(&self, current_pos: f64) -> f32 {
        let mut last_idx = 0;
        self.evaluate_single(current_pos, &mut last_idx)
    }

    #[must_use]
    pub fn evaluate_single(&self, current_pos: f64, last_idx: &mut usize) -> f32 {
        let pos_q32 = crate::fast_math::f64_to_i64_q32_32_soft_free(current_pos);
        self.evaluate_single_q32(pos_q32, last_idx)
    }

    /// Evaluates the lane at a signed Q31.32 beat position with zero `f64` / soft-float operations.
    #[must_use]
    pub fn evaluate_single_q32(&self, current_pos_q32: i64, last_idx: &mut usize) -> f32 {
        let points = &self.points;
        if points.is_empty() {
            return 0.0;
        }
        if points.len() == 1 {
            return points[0].value;
        }

        let mut t_q32 = current_pos_q32;

        if let (Some(start_idx), Some(end_idx)) = (self.loop_start_idx, self.loop_end_idx)
            && start_idx < points.len()
            && end_idx < points.len()
            && start_idx < end_idx
        {
            let loop_start_q32 =
                crate::fast_math::f64_to_i64_q32_32_soft_free(points[start_idx].position_beats);
            let loop_end_q32 =
                crate::fast_math::f64_to_i64_q32_32_soft_free(points[end_idx].position_beats);
            let loop_dur_q32 = loop_end_q32.saturating_sub(loop_start_q32);

            if loop_dur_q32 > 0 && t_q32 >= loop_start_q32 {
                let past_loop = t_q32.saturating_sub(loop_start_q32);
                t_q32 = loop_start_q32.saturating_add(past_loop % loop_dur_q32);
            }
        }

        // Start search from last_idx if it's still relevant
        let start = if *last_idx < points.len()
            && crate::fast_math::f64_to_i64_q32_32_soft_free(points[*last_idx].position_beats)
                <= t_q32
        {
            *last_idx
        } else {
            0
        };

        let mut prev_idx = None;
        let mut prev_pos_q32 = 0_i64;
        let mut next_idx = None;
        let mut next_pos_q32 = 0_i64;

        for (i, pt) in points.iter().enumerate().skip(start) {
            let pt_q32 = crate::fast_math::f64_to_i64_q32_32_soft_free(pt.position_beats);
            if pt_q32 <= t_q32 {
                prev_idx = Some(i);
                prev_pos_q32 = pt_q32;
                *last_idx = i;
            } else {
                next_idx = Some(i);
                next_pos_q32 = pt_q32;
                break;
            }
        }

        match (prev_idx, next_idx) {
            (Some(p_idx), Some(n_idx)) => {
                let prev = &points[p_idx];
                let next = &points[n_idx];
                let range_q32 = next_pos_q32.saturating_sub(prev_pos_q32);
                if range_q32 <= 0 {
                    return next.value;
                }
                let norm_t = crate::fast_math::i64_q32_32_to_f32_soft_free(
                    t_q32.saturating_sub(prev_pos_q32),
                ) / crate::fast_math::i64_q32_32_to_f32_soft_free(range_q32);
                interpolate_f32(prev.value, next.value, norm_t, &prev.curve)
            }
            (Some(p_idx), None) => points[p_idx].value,
            (None, Some(n_idx)) => points[n_idx].value,
            (None, None) => 0.0,
        }
    }

    /// Evaluates a whole block of samples efficiently.
    ///
    /// For Bezier segments the expensive Newton-Raphson solver is only
    /// invoked at sub-block boundaries (`BEZIER_SUB_BLOCK_SIZE`
    /// samples apart); intermediate samples are linearly interpolated,
    /// reducing cost from O(frames × 8 NR iterations) to
    /// O(frames / `SUB_BLOCK_SIZE` × 8 NR + frames).
    pub fn evaluate_block(
        &self,
        start_pos: f64,
        beats_per_sample: f64,
        frames: usize,
        output: &mut [f32],
    ) {
        let start_q32 = crate::fast_math::f64_to_i64_q32_32_soft_free(start_pos);
        let step_q32 = crate::fast_math::f64_to_i64_q32_32_soft_free(beats_per_sample);
        self.evaluate_block_q32(start_q32, step_q32, frames, output);
    }

    /// Evaluates a whole block of samples at signed Q31.32 beat coordinates (`0` soft-float).
    pub fn evaluate_block_q32(
        &self,
        start_pos_q32: i64,
        beats_per_sample_q32: i64,
        frames: usize,
        output: &mut [f32],
    ) {
        if self.points.is_empty() {
            output.fill(0.0);
            return;
        }
        if self.points.len() == 1 {
            output.fill(self.points[0].value);
            return;
        }

        // Check whether any segment in the lane uses Bezier curves.
        let has_bezier = self
            .points
            .iter()
            .any(|p| matches!(p.curve, CurveType::Bezier { .. }));

        let mut last_idx = 0;

        if has_bezier {
            // Sub-block path: evaluate at boundaries, linearly interpolate between.
            let sub = BEZIER_SUB_BLOCK_SIZE;
            let mut prev_val = self.evaluate_single_q32(start_pos_q32, &mut last_idx);
            let mut block_start = 0_usize;

            while block_start < frames {
                let block_end = (block_start + sub).min(frames);
                let next_pos_q32 = start_pos_q32
                    .saturating_add((block_end as i64).saturating_mul(beats_per_sample_q32));
                let next_val = self.evaluate_single_q32(next_pos_q32, &mut last_idx);

                let span = (block_end - block_start) as f32;
                if span > 0.0 {
                    let inv_span = 1.0 / span;
                    for (offset, val) in output[block_start..block_end].iter_mut().enumerate() {
                        let frac = offset as f32 * inv_span;
                        *val = prev_val + (next_val - prev_val) * frac;
                    }
                }

                prev_val = next_val;
                block_start = block_end;
            }
        } else {
            // Fast path: no Bezier curves → per-sample evaluation is cheap.
            let mut current_pos_q32 = start_pos_q32;
            for val in output.iter_mut().take(frames) {
                *val = self.evaluate_single_q32(current_pos_q32, &mut last_idx);
                current_pos_q32 = current_pos_q32.saturating_add(beats_per_sample_q32);
            }
        }
    }
}

/// Pure-`f32` curve interpolation (`0` soft-float calls on Cortex-M33).
#[must_use]
fn interpolate_f32(v1: f32, v2: f32, t: f32, curve: &CurveType) -> f32 {
    match *curve {
        CurveType::Linear => v1 + (v2 - v1) * t,
        CurveType::Exponential => {
            let t_exp = (crate::fast_math::fast_exp(EXPONENTIAL_CURVE_FACTOR * t) - 1.0)
                / (crate::fast_math::fast_exp(EXPONENTIAL_CURVE_FACTOR) - 1.0);
            v1 + (v2 - v1) * t_exp
        }
        CurveType::Hold => v1,
        CurveType::Bezier {
            control_x1,
            control_y1,
            control_x2,
            control_y2,
        } => {
            let cx1 = crate::fast_math::f64_to_f32_soft_free(control_x1);
            let cy1 = crate::fast_math::f64_to_f32_soft_free(control_y1);
            let cx2 = crate::fast_math::f64_to_f32_soft_free(control_x2);
            let cy2 = crate::fast_math::f64_to_f32_soft_free(control_y2);
            let mut u = t;
            for _ in 0..BEZIER_NEWTON_ITERATIONS {
                let mt = 1.0 - u;
                let x = 3.0 * mt * mt * u * cx1 + 3.0 * mt * u * u * cx2 + u * u * u;
                let dx =
                    3.0 * mt * mt * cx1 + 6.0 * u * mt * (cx2 - cx1) + 3.0 * u * u * (1.0 - cx2);
                if crate::fast_math::ieee754::fast_absf(dx) < BEZIER_DERIVATIVE_EPS {
                    break;
                }
                u = (u - (x - t) / dx).clamp(0.0, 1.0);
            }
            let mt = 1.0 - u;
            let t_y = 3.0 * mt * mt * u * cy1 + 3.0 * mt * u * u * cy2 + u * u * u;
            v1 + (v2 - v1) * t_y
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    fn make_linear_lane() -> AutomationLane<f32> {
        AutomationLane {
            points: vec![
                AutomationPoint {
                    position_beats: 0.0,
                    value: 0.0,
                    curve: CurveType::Linear,
                },
                AutomationPoint {
                    position_beats: 1.0,
                    value: 1.0,
                    curve: CurveType::Linear,
                },
            ],
            loop_start_idx: None,
            loop_end_idx: None,
        }
    }

    fn make_bezier_lane() -> AutomationLane<f32> {
        AutomationLane {
            points: vec![
                AutomationPoint {
                    position_beats: 0.0,
                    value: 0.0,
                    curve: CurveType::Bezier {
                        control_x1: 0.25,
                        control_y1: 0.0,
                        control_x2: 0.75,
                        control_y2: 1.0,
                    },
                },
                AutomationPoint {
                    position_beats: 1.0,
                    value: 1.0,
                    curve: CurveType::Linear,
                },
            ],
            loop_start_idx: None,
            loop_end_idx: None,
        }
    }

    #[test]
    fn test_linear_evaluate_block_matches_single() {
        let lane = make_linear_lane();
        let frames = 128;
        let beats_per_sample = 1.0 / frames as f64;
        let mut block_out = vec![0.0f32; frames];
        lane.evaluate_block(0.0, beats_per_sample, frames, &mut block_out);

        for (i, val) in block_out.iter().enumerate() {
            let expected = lane.evaluate_at(i as f64 * beats_per_sample);
            assert!(
                (val - expected).abs() < 1e-5,
                "Mismatch at frame {i}: block={val}, single={expected}"
            );
        }
    }

    #[test]
    fn test_bezier_evaluate_block_sub_block_accuracy() {
        // Bezier uses sub-block interpolation; verify the error at
        // sub-block boundaries is zero and the mid-block error is bounded.
        let lane = make_bezier_lane();
        let frames = 256;
        let beats_per_sample = 1.0 / frames as f64;
        let mut block_out = vec![0.0f32; frames];
        lane.evaluate_block(0.0, beats_per_sample, frames, &mut block_out);

        // Values at sub-block boundaries must match evaluate_single exactly.
        for i in (0..frames).step_by(BEZIER_SUB_BLOCK_SIZE) {
            let expected = lane.evaluate_at(i as f64 * beats_per_sample);
            assert!(
                (block_out[i] - expected).abs() < 1e-5,
                "Boundary mismatch at frame {i}: block={}, single={expected}",
                block_out[i]
            );
        }

        // Mid-block values should still be reasonably close (linear
        // approximation of a smooth curve over 16 samples).
        let max_error: f32 = block_out
            .iter()
            .enumerate()
            .map(|(i, val)| {
                let expected = lane.evaluate_at(i as f64 * beats_per_sample);
                (val - expected).abs()
            })
            .fold(0.0f32, f32::max);
        assert!(
            max_error < 0.05,
            "Sub-block interpolation error too large: {max_error}"
        );
    }

    #[test]
    fn test_evaluate_block_empty_lane() {
        let lane: AutomationLane<f32> = AutomationLane::default();
        let mut output = vec![42.0; 64];
        lane.evaluate_block(0.0, 0.01, 64, &mut output);
        assert!(output.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn test_evaluate_block_single_point() {
        let lane = AutomationLane {
            points: vec![AutomationPoint {
                position_beats: 0.0,
                value: 0.75,
                curve: CurveType::Linear,
            }],
            loop_start_idx: None,
            loop_end_idx: None,
        };
        let mut output = vec![0.0; 64];
        lane.evaluate_block(0.0, 0.01, 64, &mut output);
        assert!(output.iter().all(|v| (*v - 0.75).abs() < 1e-6));
    }

    #[test]
    fn test_evaluate_block_hold_curve() {
        let lane = AutomationLane {
            points: vec![
                AutomationPoint {
                    position_beats: 0.0,
                    value: 0.5,
                    curve: CurveType::Hold,
                },
                AutomationPoint {
                    position_beats: 1.0,
                    value: 1.0,
                    curve: CurveType::Linear,
                },
            ],
            loop_start_idx: None,
            loop_end_idx: None,
        };
        let mut output = vec![0.0; 64];
        let beats_per_sample = 1.0 / 64.0;
        lane.evaluate_block(0.0, beats_per_sample, 64, &mut output);

        // All values between beat 0 and 1 should be the hold value (0.5),
        // never approaching 1.0 before the next point.
        for val in &output[..63] {
            assert!(
                (*val - 0.5).abs() < 1e-5,
                "Hold should keep value at 0.5, got {val}"
            );
        }
    }

    #[test]
    fn test_sub_block_size_constant_is_power_of_two() {
        assert!(BEZIER_SUB_BLOCK_SIZE.is_power_of_two());
    }

    /// Acceptance criterion: Linear automation ramp produces smoothly
    /// interpolated values per-sample via `evaluate_block`.
    #[test]
    fn test_linear_ramp_per_sample_interpolation() {
        const N: usize = 256;
        let lane = make_linear_lane(); // 0.0 @ beat 0.0 → 1.0 @ beat 1.0
        let beats_per_sample = 1.0 / (N - 1) as f64;
        let mut output = vec![0.0f32; N];
        lane.evaluate_block(0.0, beats_per_sample, N, &mut output);

        for (i, &val) in output.iter().enumerate() {
            let expected = i as f32 / (N - 1) as f32;
            assert!(
                (val - expected).abs() < 1e-5,
                "Sample {i}: expected {expected}, got {val}",
            );
        }

        // Verify boundary values exactly
        assert!(
            output[0].abs() < 1e-6,
            "First sample should be ~0.0, got {}",
            output[0]
        );
        assert!(
            (output[N - 1] - 1.0).abs() < 1e-5,
            "Last sample should be ~1.0, got {}",
            output[N - 1]
        );
    }

    #[test]
    fn test_evaluate_single_q32_extreme_loop_and_segment_bounds_no_overflow() {
        // `-2^30` beats maps to exact `i64::MIN / 2` in Q31.32; `-2^31` maps to `i64::MIN`.
        const NEG_HALF_RANGE_BEATS: f64 = -1_073_741_824.0;
        const NEG_FULL_RANGE_BEATS: f64 = -2_147_483_648.0;
        const POS_LARGE_BEATS: f64 = 2_000_000_000.0;
        const EXTRA_OFFSET_Q32: i64 = 1_000;

        // 1. Loop wrap with `loop_start = i64::MIN / 2` and `t = i64::MAX` / `i64::MAX / 2`.
        let half_loop_lane = AutomationLane {
            points: vec![
                AutomationPoint {
                    position_beats: NEG_HALF_RANGE_BEATS,
                    value: 0.0,
                    curve: CurveType::Linear,
                },
                AutomationPoint {
                    position_beats: 0.0,
                    value: 1.0,
                    curve: CurveType::Linear,
                },
            ],
            loop_start_idx: Some(0),
            loop_end_idx: Some(1),
        };
        let mut last_idx = 0;
        let val_half = half_loop_lane.evaluate_single_q32(i64::MAX / 2, &mut last_idx);
        assert!(val_half.is_finite() && (0.0..=1.0).contains(&val_half));
        let val_max = half_loop_lane.evaluate_single_q32(i64::MAX, &mut last_idx);
        assert!(val_max.is_finite() && (0.0..=1.0).contains(&val_max));

        // 2. Loop wrap with `loop_start = i64::MIN` and `t = i64::MAX / 2`.
        let full_loop_lane = AutomationLane {
            points: vec![
                AutomationPoint {
                    position_beats: NEG_FULL_RANGE_BEATS,
                    value: 0.0,
                    curve: CurveType::Linear,
                },
                AutomationPoint {
                    position_beats: 0.0,
                    value: 1.0,
                    curve: CurveType::Linear,
                },
            ],
            loop_start_idx: Some(0),
            loop_end_idx: Some(1),
        };
        let mut full_idx = 0;
        let val_full = full_loop_lane.evaluate_single_q32(i64::MAX / 2, &mut full_idx);
        assert!(val_full.is_finite() && (0.0..=1.0).contains(&val_full));

        // 3. Non-looping segment interpolation with `prev_pos = i64::MIN / 2` and `t > i64::MAX / 2`.
        let wide_segment_lane = AutomationLane {
            points: vec![
                AutomationPoint {
                    position_beats: NEG_HALF_RANGE_BEATS,
                    value: 0.0,
                    curve: CurveType::Linear,
                },
                AutomationPoint {
                    position_beats: POS_LARGE_BEATS,
                    value: 1.0,
                    curve: CurveType::Linear,
                },
            ],
            loop_start_idx: None,
            loop_end_idx: None,
        };
        let mut seg_idx = 0;
        let val_seg =
            wide_segment_lane.evaluate_single_q32((i64::MAX / 2) + EXTRA_OFFSET_Q32, &mut seg_idx);
        assert!(val_seg.is_finite() && (0.0..=1.0).contains(&val_seg));
    }
}
