use crate::{
    fast_math::ext::FastMathExt,
    graph::{DataValue, ProcessContext},
};

/// Default smoothing time in milliseconds (~5ms gives responsive, click-free transitions).
const DEFAULT_SMOOTHING_TIME_MS: f32 = 5.0;
/// Default sample rate in Hz used when constructing a smoother.
const DEFAULT_SMOOTHER_SAMPLE_RATE_HZ: f32 = 44_100.0;
/// Milliseconds-to-seconds scale factor.
const MS_TO_SECONDS: f32 = 0.001;
/// Minimum sample-rate delta (Hz) that triggers recalculating the smoothing coefficient.
const SAMPLE_RATE_CHANGE_EPSILON_HZ: f32 = 0.5;
/// Minimum smoothing-time delta (ms) that triggers recalculating the smoothing coefficient.
const TIME_MS_CHANGE_EPSILON_MS: f32 = 1.0e-6;
/// Difference threshold below which `current_value` snaps exactly to `target_value`.
const SNAP_TO_TARGET_EPSILON: f32 = 1.0e-6;
/// Magnitude threshold below which `current_value` snaps to `0.0` to avoid denormals.
const DENORMAL_SNAP_THRESHOLD: f32 = 1.0e-30;
/// Stability tolerance reported by [`GraphParameterSmoother::is_stable`].
const STABLE_EPSILON: f32 = 1.0e-4;
/// Step count below which exact iterative stepping beats closed-form `fast_powf`.
const CLOSED_FORM_ADVANCE_MIN_FRAMES: usize = 5;

/// Compute the one-pole smoothing coefficient from a time constant and sample rate.
///
/// `alpha = 1 - exp(-1 / (time_ms * 0.001 * sample_rate))`
///
/// Returns a value in (0, 1]. Higher sample rates produce smaller alpha,
/// keeping the smoothing duration constant in wall-clock time.
#[inline]
fn smoothing_coefficient(time_ms: f32, sample_rate: f32) -> f32 {
    if time_ms <= 0.0 || sample_rate <= 0.0 {
        return 1.0; // instant snap
    }
    let tau_samples = time_ms * MS_TO_SECONDS * sample_rate;
    1.0 - (-1.0 / tau_samples).fast_exp()
}

/// Smoothes parameter changes to avoid clicks.
///
/// The smoothing coefficient is derived from a time constant and the sample rate,
/// ensuring consistent smoothing speed at any sample rate. Use [`Self::set_sample_rate`]
/// to configure.
#[derive(Debug, Clone)]
pub struct GraphParameterSmoother {
    /// Current smoothed value.
    pub current_value: f32,
    /// Target value to smooth towards.
    pub target_value: f32,
    /// Smoothing coefficient (per-sample). Derived from `smoothing_time_ms` and sample rate.
    pub coefficient: f32,
    /// Smoothing time constant in milliseconds. Controls how fast the smoother
    /// converges (≈63% of the way to target in this many ms).
    pub smoothing_time_ms: f32,
    /// Sample rate for which `coefficient` was last computed.
    last_sample_rate: f32,
}

impl Default for GraphParameterSmoother {
    fn default() -> Self {
        Self::with_time_ms(0.0, DEFAULT_SMOOTHING_TIME_MS)
    }
}

impl GraphParameterSmoother {
    #[must_use]
    pub fn new(initial_value: f32) -> Self {
        Self::with_time_ms(initial_value, DEFAULT_SMOOTHING_TIME_MS)
    }

    /// Creates a smoother with a specific smoothing time in milliseconds.
    #[must_use]
    pub fn with_time_ms(initial_value: f32, time_ms: f32) -> Self {
        let safe = if initial_value.is_finite() {
            initial_value
        } else {
            0.0
        };
        let safe_ms = if time_ms.is_finite() {
            time_ms
        } else {
            DEFAULT_SMOOTHING_TIME_MS
        };
        Self {
            current_value: safe,
            target_value: safe,
            coefficient: smoothing_coefficient(safe_ms, DEFAULT_SMOOTHER_SAMPLE_RATE_HZ),
            smoothing_time_ms: safe_ms,
            last_sample_rate: DEFAULT_SMOOTHER_SAMPLE_RATE_HZ,
        }
    }

    /// Ensures `current_value` and `target_value` are finite, preventing NaN/Inf latches.
    #[inline]
    const fn sanitize_endpoints(&mut self) {
        if !self.current_value.is_finite() {
            self.current_value = if self.target_value.is_finite() {
                self.target_value
            } else {
                0.0
            };
        }
        if !self.target_value.is_finite() {
            self.target_value = self.current_value;
        }
    }

    /// Snaps `current_value` to `target_value` when converged and flushes near-denormals to `0.0`.
    #[inline]
    const fn snap_endpoints(&mut self) {
        if (self.current_value - self.target_value).abs() < SNAP_TO_TARGET_EPSILON {
            self.current_value = self.target_value;
        }
        if self.current_value.abs() < DENORMAL_SNAP_THRESHOLD {
            self.current_value = 0.0;
        }
    }

    /// Recalculates the smoothing coefficient for the given sample rate.
    ///
    /// Call this whenever the sample rate changes (e.g. at the start of each
    /// process block when `context.sample_rate` may have changed).
    #[inline]
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        if sample_rate.is_finite()
            && (self.last_sample_rate - sample_rate).abs() > SAMPLE_RATE_CHANGE_EPSILON_HZ
        {
            self.last_sample_rate = sample_rate;
            self.coefficient = smoothing_coefficient(self.smoothing_time_ms, sample_rate);
        }
    }

    /// Sets the smoothing time in milliseconds and recalculates the coefficient.
    #[inline]
    pub fn set_smoothing_time_ms(&mut self, time_ms: f32, sample_rate: f32) {
        if !time_ms.is_finite() || !sample_rate.is_finite() {
            return;
        }
        if (self.smoothing_time_ms - time_ms).abs() > TIME_MS_CHANGE_EPSILON_MS
            || (self.last_sample_rate - sample_rate).abs() > SAMPLE_RATE_CHANGE_EPSILON_HZ
        {
            self.smoothing_time_ms = time_ms;
            self.last_sample_rate = sample_rate;
            self.coefficient = smoothing_coefficient(time_ms, sample_rate);
        }
    }

    pub const fn reset(&mut self, value: f32) {
        if value.is_finite() {
            self.current_value = value;
            self.target_value = value;
        }
    }

    pub const fn set_target(&mut self, target: f32) {
        if target.is_finite() {
            self.target_value = target;
        }
    }

    #[must_use]
    #[inline]
    pub const fn current(&self) -> f32 {
        self.current_value
    }

    #[must_use]
    #[inline]
    pub const fn target(&self) -> f32 {
        self.target_value
    }

    #[must_use]
    #[inline]
    pub fn next_value(&mut self) -> f32 {
        self.sanitize_endpoints();
        if self.current_value == self.target_value {
            return self.current_value;
        }
        self.current_value += (self.target_value - self.current_value) * self.coefficient;
        self.snap_endpoints();
        self.current_value
    }

    #[must_use]
    pub const fn is_stable(&self) -> bool {
        (self.current_value - self.target_value).abs() < STABLE_EPSILON
    }

    #[must_use]
    pub const fn is_settled(&self) -> bool {
        self.current_value == self.target_value
    }

    /// Advances the smoother by `n` samples in O(1) using the closed-form
    /// exponential decay: `current = target + (current - target) * (1 - α)^n`.
    ///
    /// This is equivalent to calling [`Self::next_value`] `n` times without
    /// per-sample loop overhead, while keeping exact arithmetic for tiny counts
    /// and instant snaps (`coefficient >= 1.0`).
    #[inline]
    pub fn advance_n(&mut self, n: usize) {
        self.sanitize_endpoints();
        if n == 0 || self.current_value == self.target_value {
            return;
        }
        let alpha = self.coefficient;
        if !alpha.is_finite() || alpha <= 0.0 {
            return;
        }
        if alpha >= 1.0 {
            self.current_value = self.target_value;
            self.snap_endpoints();
            return;
        }
        if n < CLOSED_FORM_ADVANCE_MIN_FRAMES {
            let target = self.target_value;
            let mut cur = self.current_value;
            for _ in 0..n {
                cur += (target - cur) * alpha;
            }
            self.current_value = cur;
        } else {
            let decay = (1.0_f32 - alpha).fast_powf(n as f32);
            self.current_value =
                self.target_value + (self.current_value - self.target_value) * decay;
        }
        self.snap_endpoints();
    }

    pub fn get_smoothed_buffer_from_mod(
        &mut self,
        mod_buf: Option<&[f32]>,
        frames: usize,
        output: &mut [f32],
    ) {
        if let Some(b) = mod_buf {
            let len = b.len().min(output.len());
            self.fill_ramp(len, &mut output[..len]);
            for (out, &mod_sample) in output[..len].iter_mut().zip(&b[..len]) {
                let m = if mod_sample.is_finite() {
                    mod_sample
                } else {
                    0.0
                };
                *out += m;
            }
            if len < output.len() {
                let last_mod = b.last().copied().filter(|m| m.is_finite()).unwrap_or(0.0);
                let last_val = self.current_value + last_mod;
                output[len..].fill(last_val);
                self.current_value = last_val;
                // Don't accumulate last_mod into target_value — that causes
                // unbounded drift over repeated calls with modulation.
            } else if len > 0 {
                self.current_value = output[len - 1];
            }
        } else {
            self.fill_ramp(frames, output);
        }
    }

    pub fn get_smoothed_parameter_buffer(
        &mut self,
        context: &ProcessContext,
        param_idx: Option<usize>,
        mod_val_opt: Option<&DataValue>,
        frames: usize,
        output: &mut [f32],
    ) {
        if let Some(val) = mod_val_opt {
            // Audio-rate or port modulation overrides arranger automation
            self.get_smoothed_buffer(Some(val), frames, output);
        } else if let Some(idx) = param_idx {
            if idx < context.param_slices.len()
                && let Some(auto_slice) = context.param_slices[idx]
            {
                self.copy_and_backfill_slice(auto_slice, output.len(), output);
            } else {
                self.get_smoothed_buffer(None, frames, output);
            }
        } else {
            // Standard smoother fallback
            self.get_smoothed_buffer(None, frames, output);
        }
    }

    pub fn get_smoothed_buffer(
        &mut self,
        input: Option<&DataValue>,
        frames: usize,
        output: &mut [f32],
    ) {
        match input {
            Some(DataValue::Audio(auto_vec)) => {
                self.copy_and_backfill_slice(auto_vec.buffer.as_vec(), frames, output);
            }
            Some(DataValue::Automation(auto_buf)) => {
                self.copy_and_backfill_slice(auto_buf.audio.buffer.as_vec(), frames, output);
            }
            Some(DataValue::Control(v)) => {
                if v.is_finite() {
                    self.target_value = *v;
                }
                self.fill_ramp(frames, output);
            }
            None | Some(_) => {
                self.fill_ramp(frames, output);
            }
        }
    }

    fn copy_and_backfill_slice(&mut self, slice: &[f32], frames: usize, output: &mut [f32]) {
        let fallback = if self.target_value.is_finite() {
            self.target_value
        } else if self.current_value.is_finite() {
            self.current_value
        } else {
            0.0
        };
        let len = slice.len().min(output.len()).min(frames);
        for (dst, &src) in output[..len].iter_mut().zip(&slice[..len]) {
            *dst = if src.is_finite() { src } else { fallback };
        }
        if len < output.len() {
            let last = slice
                .last()
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(fallback);
            output[len..].fill(last);
            self.current_value = last;
            self.target_value = last;
        } else if len > 0 {
            self.current_value = output[len - 1];
            self.target_value = self.current_value;
        }
    }

    fn fill_ramp(&mut self, frames: usize, output: &mut [f32]) {
        self.sanitize_endpoints();
        let n = frames.min(output.len());
        let target = self.target_value;
        let mut cur = self.current_value;
        if cur == target {
            output[..n].fill(cur);
            return;
        }
        let alpha = self.coefficient;
        for out in &mut output[..n] {
            cur += (target - cur) * alpha;
            *out = cur;
        }
        self.current_value = cur;
        self.snap_endpoints();
    }

    #[inline]
    pub fn next_smoothed(&mut self) -> f32 {
        self.next_value()
    }

    /// Advances the smoother by `frames` samples in O(1) without returning intermediate values.
    #[inline]
    pub fn advance_by(&mut self, frames: usize) {
        self.advance_n(frames);
    }
}
