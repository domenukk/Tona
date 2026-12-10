//! Strongly-typed parameter wrappers for DSP nodes.
//!
//! These types provide zero-cost abstractions over raw f32 values and slices,
//! enabling sample-accurate, branchless parameter access in the audio hot path.

/// A continuous parameter buffer for the current processing block.
///
/// Always exactly `frames` long. The macro fills this from either:
/// - A constant value (splat from stored f32)
/// - An automation curve slice
/// - An audio-rate modulation buffer
///
/// # Performance
/// When `is_constant` is true, the node can skip per-sample iteration and
/// use SIMD fast-paths. The `base()` method returns the block-rate value
/// without indexing.
///
/// # Example
/// ```rust
/// # use tonband::graph::param::Param;
/// # struct DummyFilter;
/// # impl DummyFilter { fn set_cutoff(&mut self, _: f32) {} }
/// # struct MyNode { filter: DummyFilter }
/// # impl MyNode {
/// fn process(&mut self, cutoff: Param<'_>, frames: usize) {
///     if cutoff.is_constant() {
///         // Block-rate fast path
///         self.filter.set_cutoff(cutoff.base());
///     } else {
///         // Sample-accurate path
///         for i in 0..frames {
///             self.filter.set_cutoff(cutoff.at(i));
///             // ...
///         }
///     }
/// }
/// # }
/// ```
#[derive(Debug, Clone, Copy)]
pub struct Param<'a> {
    buffer: Option<&'a [f32]>,
    constant_value: f32,
    is_constant: bool,
    mod_range: Option<(f32, f32, f32)>,
    channels: usize,
}

impl<'a> Param<'a> {
    /// Creates a parameter from a constant value.
    #[inline(always)]
    #[must_use]
    pub const fn constant(val: f32) -> Self {
        let clean = if val.is_finite() { val } else { 0.0 };
        Self {
            buffer: None,
            constant_value: clean,
            is_constant: true,
            mod_range: None,
            channels: 1,
        }
    }

    /// Creates a parameter from an audio-rate buffer.
    #[inline(always)]
    #[must_use]
    pub const fn varying(buffer: &'a [f32]) -> Self {
        let const_val = if buffer.is_empty() || !buffer[0].is_finite() {
            0.0
        } else {
            buffer[0]
        };
        Self {
            buffer: Some(buffer),
            constant_value: const_val,
            is_constant: false,
            mod_range: None,
            channels: 1,
        }
    }

    /// Creates a parameter modulated by a `ctx.param_slice` buffer around `base_val` within `[min, max]`.
    #[inline(always)]
    #[must_use]
    pub fn modulated(buffer: &'a [f32], base_val: f32, min: f32, max: f32) -> Self {
        let clean_min = if min.is_finite() { min } else { 0.0 };
        let clean_max = if max.is_finite() && max >= clean_min {
            max
        } else {
            clean_min
        };
        let clean_base = if base_val.is_finite() {
            base_val
        } else {
            0.0_f32.clamp(clean_min, clean_max)
        };
        let first_mod = buffer.first().copied().unwrap_or(0.0);
        let span = (clean_max - clean_min).max(1.0);
        let modulated_base = if first_mod.is_finite() {
            (clean_base + first_mod * span).clamp(clean_min, clean_max)
        } else {
            clean_base
        };
        Self {
            buffer: Some(buffer),
            constant_value: modulated_base,
            is_constant: false,
            mod_range: Some((clean_base, clean_min, clean_max)),
            channels: 1,
        }
    }

    /// Creates a parameter from a pooled audio buffer.
    #[inline(always)]
    #[must_use]
    pub fn from_audio_buffer(buffer: &'a crate::graph::AudioBuffer) -> Self {
        let raw = buffer.as_raw();
        let first = raw.first().copied().unwrap_or(0.0);
        Self {
            buffer: Some(raw),
            constant_value: if first.is_finite() { first } else { 0.0 },
            is_constant: false,
            mod_range: None,
            channels: buffer.channels().max(1),
        }
    }

    /// Returns the value at the given sample frame.
    ///
    /// If `frame` is out of bounds, returns the last value in the buffer
    /// (or `constant_value` if the buffer is empty).
    #[inline(always)]
    #[must_use]
    pub fn at(&self, frame: usize) -> f32 {
        if self.is_constant {
            self.constant_value
        } else {
            match self.buffer {
                Some(buf) if !buf.is_empty() => {
                    let ch = self.channels.max(1);
                    let max_frame = (buf.len() / ch).saturating_sub(1);
                    let raw = buf[(frame.min(max_frame) * ch).min(buf.len() - 1)];
                    if let Some((base_val, min, max)) = self.mod_range {
                        if raw.is_finite() {
                            (base_val + raw * (max - min).max(1.0)).clamp(min, max)
                        } else {
                            base_val
                        }
                    } else if raw.is_finite() {
                        raw
                    } else {
                        self.constant_value
                    }
                }
                _ => self.constant_value,
            }
        }
    }

    /// Returns true if all samples in the buffer are identical.
    #[inline(always)]
    #[must_use]
    pub const fn is_constant(&self) -> bool {
        self.is_constant
    }

    /// Returns true if this parameter already offsets and clamps around `base_val` via [`Param::modulated`].
    #[inline(always)]
    #[must_use]
    pub const fn is_modulated(&self) -> bool {
        self.mod_range.is_some()
    }

    /// Returns the first sample value (useful for block-rate processing).
    #[inline(always)]
    #[must_use]
    pub const fn base(&self) -> f32 {
        self.constant_value
    }

    /// Returns this parameter with a statically set value limited to its listed `range`.
    ///
    /// A connected or modulated buffer is returned unchanged: modulation is limited where it is
    /// produced ([`Param::modulated`] and the `ModMap` node clamp to the same listed range).
    #[inline(always)]
    #[must_use]
    pub const fn limited_to(mut self, range: ListedRange) -> Self {
        if self.is_constant {
            self.constant_value = range.apply(self.constant_value);
        }
        self
    }

    /// Returns the raw f32 slice for SIMD processing, or an empty slice if constant.
    ///
    /// Check `is_constant()` before calling.
    #[inline(always)]
    #[must_use]
    pub const fn as_slice(&self) -> &'a [f32] {
        match self.buffer {
            Some(b) => b,
            None => &[],
        }
    }

    /// Returns the buffer if it exists, otherwise None.
    #[inline(always)]
    #[must_use]
    pub const fn as_option_slice(&self) -> Option<&'a [f32]> {
        self.buffer
    }

    /// Returns the channel stride per sample frame in the backing buffer (`1` when mono/constant).
    #[inline(always)]
    #[must_use]
    pub const fn channels(&self) -> usize {
        self.channels
    }

    /// Returns the number of samples in the buffer, or 1 if constant.
    #[inline(always)]
    #[must_use]
    pub fn len(&self) -> usize {
        self.buffer.map_or(1, <[f32]>::len)
    }

    /// Returns true if the buffer is empty.
    #[inline(always)]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.buffer.is_some_and(<[f32]>::is_empty)
    }

    /// Returns an iterator over the parameter values for the given number of frames.
    #[inline(always)]
    #[must_use]
    pub const fn iter(&self, frames: usize) -> ParamIter<'a> {
        ParamIter {
            param: *self,
            frame: 0,
            frames,
        }
    }
}

/// Listed range of a parameter (`ParameterDefinition::min ..= max`) as the engine applies it.
///
/// Nodes limit statically set values with the same numbers their parameter metadata lists, so
/// knob ranges, generated docs and compiler diagnostics describe what the engine does
/// (`tests/registry_bounds_match_engine_test.rs` audits every registered module).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ListedRange {
    /// Smallest value the engine applies.
    pub min: f32,
    /// Largest value the engine applies.
    pub max: f32,
}

impl ListedRange {
    /// Creates the range `min ..= max`.
    #[inline(always)]
    #[must_use]
    pub const fn new(min: f32, max: f32) -> Self {
        Self { min, max }
    }

    /// Limits `value` to the range. A non-finite `NaN` is returned unchanged.
    #[inline(always)]
    #[must_use]
    pub const fn apply(self, value: f32) -> f32 {
        if value < self.min {
            self.min
        } else if value > self.max {
            self.max
        } else {
            value
        }
    }
}

/// An iterator over parameter values, yielding one `f32` per frame via [`Param::at`].
///
/// Preserves modulation range scaling (`mod_range`), stereo channel striding (`channels`),
/// and last-sample clamping identically to [`Param::at`].
#[derive(Debug, Clone)]
pub struct ParamIter<'a> {
    param: Param<'a>,
    frame: usize,
    frames: usize,
}

impl Iterator for ParamIter<'_> {
    type Item = f32;

    #[inline(always)]
    fn next(&mut self) -> Option<Self::Item> {
        if self.frame < self.frames {
            let f = self.frame;
            self.frame += 1;
            Some(self.param.at(f))
        } else {
            None
        }
    }

    #[inline(always)]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.frames.saturating_sub(self.frame);
        (len, Some(len))
    }
}

impl ExactSizeIterator for ParamIter<'_> {}

/// A boolean parameter wrapper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoolParam(pub bool);

impl BoolParam {
    /// Returns the boolean value.
    #[must_use]
    pub const fn get(&self) -> bool {
        self.0
    }
}

/// An enum parameter wrapper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnumParam<T>(pub T);

impl<T: Copy> EnumParam<T> {
    /// Returns the enum value.
    pub const fn get(&self) -> T {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    #[test]
    fn test_param_constant() {
        let p = Param::constant(440.0);
        assert!(p.is_constant());
        assert_eq!(p.base(), 440.0);
        assert_eq!(p.at(0), 440.0);
        assert_eq!(p.at(255), 440.0);
        assert_eq!(p.len(), 1);
    }

    #[test]
    fn test_param_varying() {
        let buf: Vec<f32> = (0..128).map(|i| i as f32).collect();
        let p = Param::varying(&buf);
        assert!(!p.is_constant());
        assert_eq!(p.at(0), 0.0);
        assert_eq!(p.at(127), 127.0);
        assert_eq!(p.base(), 0.0);
    }

    #[test]
    fn limited_to_clamps_static_values_and_leaves_connected_buffers() {
        const RANGE: ListedRange = ListedRange::new(0.1, 20.0);
        assert_eq!(Param::constant(39.9).limited_to(RANGE).base(), 20.0);
        assert_eq!(Param::constant(-19.8).limited_to(RANGE).at(7), 0.1);
        assert_eq!(Param::constant(5.0).limited_to(RANGE).base(), 5.0);

        let buf = [40.0_f32, 50.0];
        let connected = Param::varying(&buf).limited_to(RANGE);
        assert_eq!(connected.base(), 40.0);
        assert_eq!(connected.at(1), 50.0);
    }

    #[test]
    fn test_param_as_slice() {
        let buf = [1.0, 2.0, 3.0];
        let p = Param::varying(&buf);
        assert_eq!(p.as_slice(), &[1.0, 2.0, 3.0]);

        let const_p = Param::constant(42.0);
        let empty: &[f32] = &[];
        assert_eq!(const_p.as_slice(), empty);
    }

    #[test]
    fn test_param_len_and_empty() {
        let buf = [0.0; 64];
        let p = Param::varying(&buf);
        assert_eq!(p.len(), 64);
        assert_ne!(p.len(), 0);

        let empty: &[f32] = &[];
        let p2 = Param::varying(empty);
        assert_eq!(p2.len(), 0);
        assert_eq!(p2.len(), 0);
    }

    #[test]
    fn test_bool_param() {
        let bp = BoolParam(true);
        assert!(bp.get());
        let bp2 = BoolParam(false);
        assert!(!bp2.get());
    }

    #[test]
    fn test_enum_param() {
        #[derive(Debug, Clone, Copy, PartialEq)]
        enum FilterMode {
            LowPass,
            HighPass,
        }
        let ep = EnumParam(FilterMode::HighPass);
        assert_eq!(ep.get(), FilterMode::HighPass);
        let ep2 = EnumParam(FilterMode::LowPass);
        assert_eq!(ep2.get(), FilterMode::LowPass);
    }
    #[test]
    fn test_param_at_oob_clamps_to_last() {
        let buf = [10.0, 20.0, 30.0];
        let p = Param::varying(&buf);
        // OOB should clamp to last value
        assert_eq!(p.at(3), 30.0);
        assert_eq!(p.at(1000), 30.0);
    }

    #[test]
    fn test_param_at_empty_buffer_returns_constant() {
        let empty: &[f32] = &[];
        let p = Param::varying(empty);
        // Empty buffer should return constant_value (0.0 for empty)
        assert_eq!(p.at(0), 0.0);
        assert_eq!(p.at(100), 0.0);
    }

    #[test]
    fn test_param_iter_respects_mod_range_and_stereo_stride() {
        // 1. Non-default mod_range: base=100, min=0, max=40 (span=40)
        let mod_buf = [0.25_f32, 0.5, -0.5];
        let p_mod = Param::modulated(&mod_buf, 100.0, 0.0, 140.0);
        let collected_mod: Vec<f32> = p_mod.iter(4).collect();
        assert_eq!(collected_mod.len(), 4);
        for (frame, &val) in collected_mod.iter().enumerate() {
            assert!(
                (val - p_mod.at(frame)).abs() < 1e-6,
                "Param::iter mod_range mismatch at frame {frame}: iter={val}, at={}",
                p_mod.at(frame)
            );
        }

        // 2. Stereo AudioBuffer striding (channels = 2): iter must read channel 0 of each frame
        let mut pool = crate::graph::AudioBufferPool::new();
        let mut stereo_buf = pool.get_audio_buffer_zeroed(3, 2);
        stereo_buf
            .as_raw_mut()
            .copy_from_slice(&[0.25_f32, -99.0, 0.5, -88.0, -0.5, -77.0]);
        let p_stereo = Param::from_audio_buffer(&stereo_buf);
        let collected_stereo: Vec<f32> = p_stereo.iter(4).collect();
        assert_eq!(collected_stereo, alloc::vec![0.25, 0.5, -0.5, -0.5]);
        for (frame, &val) in collected_stereo.iter().enumerate() {
            assert!(
                (val - p_stereo.at(frame)).abs() < 1e-6,
                "Param::iter stereo mismatch at frame {frame}: iter={val}, at={}",
                p_stereo.at(frame)
            );
        }
        pool.return_audio_buffer(stereo_buf);
    }

    #[test]
    fn test_param_sanitizes_non_finite_values() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let pc = Param::constant(bad);
            assert_eq!(pc.base(), 0.0);
            assert_eq!(pc.at(0), 0.0);
        }
        let buf = [f32::NAN, f32::INFINITY, 0.75, f32::NEG_INFINITY];
        let pv = Param::varying(&buf);
        assert_eq!(pv.base(), 0.0);
        assert_eq!(pv.at(0), 0.0);
        assert_eq!(pv.at(1), 0.0);
        assert_eq!(pv.at(2), 0.75);
        assert_eq!(pv.at(3), 0.0);
    }
}
