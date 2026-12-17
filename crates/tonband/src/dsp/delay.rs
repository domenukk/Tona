use alloc::{vec, vec::Vec};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interpolation {
    None,
    Linear,
    Hermite,
}

/// Default crossfade length in samples for click-free PDC delay transitions.
pub const DEFAULT_PDC_CROSSFADE_SAMPLES: usize = 128;

/// Fractional delay threshold below which integer-tap reads bypass interpolation.
const DELAY_FRAC_EPSILON: f32 = 1e-6;

/// Minimum delay delta required to trigger a new dual-tap crossfade.
const DELAY_CHANGE_EPSILON: f32 = 1e-4;

/// Scale factor converting `1 - cos(pi * t)` into a `[0, 1]` raised-cosine weight.
const RAISED_COSINE_HALF: f32 = 0.5;

/// A simple delay line for latency compensation.
///
/// Uses a power-of-2 sized buffer internally so that circular buffer
/// indexing can use a bitmask (`& mask`) instead of modulo (`% len`),
/// eliminating expensive division operations in the per-sample hot path.
#[derive(Debug, Clone)]
pub struct DelayLine {
    buffer: Vec<f32>,
    /// Bitmask for power-of-2 circular indexing (`buffer.len() - 1`).
    mask: usize,
    /// Write head index.
    write_pos: usize,
    /// Delay in samples.
    delay: f32,
    /// Previous delay in samples while a dual-tap crossfade is active.
    prev_delay: f32,
    /// Remaining samples in the active dual-tap crossfade (`0` when settled).
    crossfade_remaining: usize,
    /// Total duration in samples of the active crossfade.
    crossfade_total: usize,
    /// Original (non-power-of-2) capacity for clamping delay values.
    capacity: usize,
    /// `false` on a freshly pre-warmed delay line until `set_delay` or sample processing runs,
    /// ensuring initial Block-0 PDC setup snaps directly to target latency without dry ghost leak.
    delay_initialized: bool,
    pub interpolation: Interpolation,
}

impl DelayLine {
    /// Creates a new delay line with a given maximum capacity (in samples).
    ///
    /// The internal buffer is rounded up to the next power of 2 for
    /// efficient bitmask-based circular indexing.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let buf_len = (capacity + 4).next_power_of_two().max(8);
        Self {
            buffer: vec![0.0; buf_len],
            mask: buf_len - 1,
            write_pos: 0,
            delay: 0.0,
            prev_delay: 0.0,
            crossfade_remaining: 0,
            crossfade_total: 0,
            capacity,
            delay_initialized: false,
            interpolation: Interpolation::Hermite,
        }
    }

    /// Returns the configured maximum capacity (in samples) of this delay line.
    #[must_use]
    #[inline]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Consumes the delay line and returns its underlying `Vec<f32>` for deferred off-RT drop.
    #[must_use]
    #[inline]
    pub(crate) fn into_backing_vec(self) -> Vec<f32> {
        self.buffer
    }

    /// Returns the currently configured target delay in samples.
    #[must_use]
    #[inline]
    pub const fn delay(&self) -> f32 {
        self.delay
    }

    /// Returns `true` while a dual-tap crossfade between delay lengths is active.
    #[must_use]
    #[inline]
    pub const fn is_crossfading(&self) -> bool {
        self.crossfade_remaining > 0
    }

    /// Sets the current delay in samples immediately, cancelling any active crossfade.
    /// Clamps to the original capacity.
    #[inline]
    pub const fn set_delay(&mut self, delay: f32) {
        let clamped = delay.clamp(0.0, self.capacity as f32);
        self.delay = clamped;
        self.prev_delay = clamped;
        self.crossfade_remaining = 0;
        self.crossfade_total = 0;
        self.delay_initialized = true;
    }

    /// Clears all buffered audio samples and resets the write head while preserving configured delay.
    pub fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.write_pos = 0;
        self.prev_delay = self.delay;
        self.crossfade_remaining = 0;
        self.crossfade_total = 0;
    }

    /// Smoothly transitions to `new_delay_samples` using a zero-allocation dual-tap
    /// crossfade of [`DEFAULT_PDC_CROSSFADE_SAMPLES`] samples inside the preallocated
    /// ring buffer.
    #[inline]
    pub fn set_delay_crossfaded(&mut self, new_delay_samples: f32) {
        self.set_delay_crossfaded_with_len(new_delay_samples, DEFAULT_PDC_CROSSFADE_SAMPLES);
    }

    /// Smoothly transitions to `new_delay_samples` over `fade_samples` using a
    /// zero-allocation dual-tap raised-cosine crossfade inside the preallocated
    /// ring buffer.
    #[inline]
    pub fn set_delay_crossfaded_with_len(&mut self, new_delay_samples: f32, fade_samples: usize) {
        let clamped = new_delay_samples.clamp(0.0, self.capacity as f32);
        if !self.delay_initialized || fade_samples == 0 {
            self.set_delay(clamped);
            return;
        }
        if (clamped - self.delay).abs() <= DELAY_CHANGE_EPSILON {
            return;
        }
        self.prev_delay = if self.crossfade_remaining > 0
            && self.crossfade_remaining * 2 > self.crossfade_total
        {
            self.prev_delay
        } else {
            self.delay
        };
        self.delay = clamped;
        self.crossfade_total = fade_samples;
        self.crossfade_remaining = fade_samples;
    }

    #[inline]
    fn read_tap(&self, wp: usize, delay_samples: f32) -> f32 {
        if delay_samples <= 0.0 {
            return self.buffer[wp];
        }
        let delay_int = delay_samples as usize;
        let delay_frac = delay_samples - delay_int as f32;
        let mask = self.mask;
        let read_pos1 = wp.wrapping_sub(delay_int) & mask;
        let y1 = self.buffer[read_pos1];

        if delay_frac <= DELAY_FRAC_EPSILON {
            return y1;
        }

        let read_pos2 = wp.wrapping_sub(delay_int.wrapping_add(1)) & mask;
        let y2 = self.buffer[read_pos2];
        match self.interpolation {
            Interpolation::None => {
                if delay_frac < 0.5 {
                    y1
                } else {
                    y2
                }
            }
            Interpolation::Linear => y1 + delay_frac * (y2 - y1),
            Interpolation::Hermite => {
                let read_pos0 = wp.wrapping_sub(delay_int.saturating_sub(1)) & mask;
                let read_pos3 = wp.wrapping_sub(delay_int.wrapping_add(2)) & mask;
                let y0 = self.buffer[read_pos0];
                let y3 = self.buffer[read_pos3];
                let c0 = y1;
                let c1 = 0.5 * (y2 - y0);
                let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
                let c3 = 1.5 * (y1 - y2) + 0.5 * (y3 - y0);
                c0 + delay_frac * (c1 + delay_frac * (c2 + delay_frac * c3))
            }
        }
    }

    #[inline]
    fn process_sample_crossfaded(&mut self, input: f32) -> f32 {
        let wp = self.write_pos;
        self.buffer[wp] = input;

        let old_sample = self.read_tap(wp, self.prev_delay);
        let new_sample = self.read_tap(wp, self.delay);

        let done = self
            .crossfade_total
            .saturating_sub(self.crossfade_remaining);
        let t = (done as f32) / (self.crossfade_total.max(1) as f32);
        let w_new =
            RAISED_COSINE_HALF * (1.0 - crate::fast_math::cos_exact_f32(core::f32::consts::PI * t));
        let output = old_sample * (1.0 - w_new) + new_sample * w_new;

        self.crossfade_remaining = self.crossfade_remaining.saturating_sub(1);
        if self.crossfade_remaining == 0 {
            self.prev_delay = self.delay;
        }
        self.write_pos = (wp + 1) & self.mask;
        output
    }

    /// Processes a single sample: writes input, returns delayed output.
    #[inline]
    pub fn process(&mut self, input: f32) -> f32 {
        self.delay_initialized = true;
        if self.crossfade_remaining > 0 {
            return self.process_sample_crossfaded(input);
        }
        if self.delay <= 0.0 {
            return input;
        }

        // Write input
        let wp = self.write_pos;
        self.buffer[wp] = input;
        let output = self.read_tap(wp, self.delay);

        // Advance write head
        self.write_pos = (wp + 1) & self.mask;

        output
    }

    /// Processes a block of samples, automatically crossfading if a PDC
    /// delay transition is active and using the zero-overhead fast path once settled.
    #[inline]
    pub fn process_block(&mut self, input: &[f32], output: &mut [f32]) {
        let frames = input.len().min(output.len());
        if frames > 0 {
            self.delay_initialized = true;
        }
        let mut start = 0usize;
        if self.crossfade_remaining > 0 {
            let fade_frames = frames.min(self.crossfade_remaining);
            for i in 0..fade_frames {
                output[i] = self.process_sample_crossfaded(input[i]);
            }
            start = fade_frames;
            if start == frames {
                return;
            }
        }
        let in_tail = &input[start..frames];
        let out_tail = &mut output[start..frames];
        if self.delay <= 0.0 {
            out_tail.copy_from_slice(in_tail);
            return;
        }
        let delay_int = self.delay as usize;
        let delay_frac = self.delay - delay_int as f32;
        if delay_frac <= DELAY_FRAC_EPSILON {
            let mask = self.mask;
            let mut wp = self.write_pos;
            let buf = &mut self.buffer;
            for (&inp, out) in in_tail.iter().zip(out_tail.iter_mut()) {
                buf[wp] = inp;
                *out = buf[wp.wrapping_sub(delay_int) & mask];
                wp = (wp + 1) & mask;
            }
            self.write_pos = wp;
            return;
        }
        for (inp, out) in in_tail.iter().zip(out_tail.iter_mut()) {
            *out = self.process(*inp);
        }
    }

    /// Processes a block of samples in-place, automatically crossfading if a PDC
    /// delay transition is active and using the zero-overhead fast path once settled.
    #[inline]
    pub fn process_block_inplace(&mut self, buffer: &mut [f32]) {
        if !buffer.is_empty() {
            self.delay_initialized = true;
        }
        let mut start = 0usize;
        if self.crossfade_remaining > 0 {
            let fade_frames = buffer.len().min(self.crossfade_remaining);
            for sample in &mut buffer[..fade_frames] {
                *sample = self.process_sample_crossfaded(*sample);
            }
            start = fade_frames;
            if start == buffer.len() {
                return;
            }
        }
        let tail = &mut buffer[start..];
        if self.delay <= 0.0 {
            return;
        }
        let delay_int = self.delay as usize;
        let delay_frac = self.delay - delay_int as f32;
        if delay_frac <= DELAY_FRAC_EPSILON {
            let mask = self.mask;
            let mut wp = self.write_pos;
            let delay_buf = &mut self.buffer;
            for sample in tail.iter_mut() {
                delay_buf[wp] = *sample;
                *sample = delay_buf[wp.wrapping_sub(delay_int) & mask];
                wp = (wp + 1) & mask;
            }
            self.write_pos = wp;
            return;
        }
        for sample in tail.iter_mut() {
            *sample = self.process(*sample);
        }
    }

    /// Alias for [`Self::process_block_inplace`] highlighting click-free PDC
    /// crossfade support when [`Self::set_delay_crossfaded`] is active.
    #[inline]
    pub fn process_block_inplace_crossfaded(&mut self, buffer: &mut [f32]) {
        self.process_block_inplace(buffer);
    }
}

#[cfg(feature = "simd")]
/// Fill a buffer with a constant value using SIMD.
///
/// Processes 8 samples at a time via `f32x8`, then handles any
/// remaining samples with scalar stores.
#[inline]
pub fn fill_simd(buffer: &mut [f32], value: f32) {
    use wide::f32x8;

    /// Number of `f32` lanes in an `f32x8` vector.
    const LANES: usize = 8;

    let chunks = buffer.len() / LANES;
    let val = f32x8::splat(value);
    for i in 0..chunks {
        let offset = i * LANES;
        let arr: [f32; LANES] = val.into();
        buffer[offset..offset + LANES].copy_from_slice(&arr);
    }
    for sample in &mut buffer[chunks * LANES..] {
        *sample = value;
    }
}

#[cfg(feature = "simd")]
/// Mix two buffers with SIMD: `output[i] = dry[i] * (1 - mix) + wet[i] * mix`.
///
/// Useful for blending a wet (processed) signal with a dry (original) signal
/// at a given mix ratio. Processes 8 samples at a time via `f32x8`.
///
/// # Panics
///
/// All three slices (`dry`, `wet`, `output`) must have the same length.
pub fn mix_buffers_simd(dry: &[f32], wet: &[f32], output: &mut [f32], mix: f32) {
    use wide::f32x8;

    /// Number of `f32` lanes in an `f32x8` vector.
    const LANES: usize = 8;

    assert_eq!(dry.len(), wet.len());
    assert_eq!(dry.len(), output.len());

    let len = dry.len();
    let chunks = len / LANES;
    let mix_vec = f32x8::splat(mix);
    let dry_gain_vec = f32x8::splat(1.0 - mix);

    for i in 0..chunks {
        let offset = i * LANES;
        let mut d_arr = [0.0f32; LANES];
        let mut w_arr = [0.0f32; LANES];
        d_arr.copy_from_slice(&dry[offset..offset + LANES]);
        w_arr.copy_from_slice(&wet[offset..offset + LANES]);

        let d_vec = f32x8::from_array(d_arr);
        let w_vec = f32x8::from_array(w_arr);
        let result = d_vec * dry_gain_vec + w_vec * mix_vec;
        let out_arr: [f32; LANES] = result.into();
        output[offset..offset + LANES].copy_from_slice(&out_arr);
    }

    let remainder_start = chunks * LANES;
    let dry_gain = 1.0 - mix;
    for i in remainder_start..len {
        output[i] = dry[i] * dry_gain + wet[i] * mix;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_delay_basic_passthrough() {
        let mut delay = DelayLine::new(10);
        delay.set_delay(0.0);

        assert_eq!(delay.process(1.0), 1.0);
        assert_eq!(delay.process(-0.5), -0.5);

        let mut out = vec![0.0; 4];
        delay.process_block(&[1.0, 2.0, 3.0, 4.0], &mut out);
        assert_eq!(out, vec![1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn test_delay_sample() {
        let mut delay = DelayLine::new(10);
        delay.set_delay(2.0);

        // buffer is empty, so first two samples should return 0.0
        assert_eq!(delay.process(1.0), 0.0);
        assert_eq!(delay.process(2.0), 0.0);

        // 3rd sample returns the 1st input (1.0)
        assert_eq!(delay.process(3.0), 1.0);
        // 4th sample returns the 2nd input (2.0)
        assert_eq!(delay.process(4.0), 2.0);
    }

    #[test]
    fn test_delay_block() {
        let mut delay = DelayLine::new(10);
        delay.set_delay(3.0);

        let input = [1.0, 2.0, 3.0, 4.0, 5.0];
        let mut out = [0.0; 5];

        delay.process_block(&input, &mut out);

        // delay is 3, so first 3 should be 0.0, then 1.0, 2.0
        assert_eq!(out, [0.0, 0.0, 0.0, 1.0, 2.0]);
    }

    #[test]
    fn test_delay_wrap_around() {
        let mut delay = DelayLine::new(5);
        delay.set_delay(3.0);

        // write 4 samples to shift the write_pos near the end
        delay.process(1.0);
        delay.process(2.0);
        delay.process(3.0);
        delay.process(4.0);

        // buffer currently logically holds: [.. 2.0, 3.0, 4.0] and delay is 3
        assert_eq!(delay.process(5.0), 2.0);
        assert_eq!(delay.process(6.0), 3.0);
        assert_eq!(delay.process(7.0), 4.0);
        assert_eq!(delay.process(8.0), 5.0);
    }

    #[test]
    fn test_fractional_delay() {
        let mut delay = DelayLine::new(10);
        delay.set_delay(1.5);

        delay.process(0.0);
        delay.process(1.0);
        let out = delay.process(2.0);
        // Interpolating halfway between 0.0 and 1.0
        assert!(out > 0.0 && out < 1.0);
    }

    /// Verify delay at capacity boundary: delay equals buffer length.
    /// Note: with write-before-read and delay==capacity, the read wraps
    /// to the write position, so output equals input for a power-of-2 buffer.
    /// We verify the output is finite and consistent.
    #[test]
    fn test_delay_at_capacity_boundary() {
        let capacity = 8;
        let mut delay = DelayLine::new(capacity);
        delay.set_delay(capacity as f32);

        // With delay==capacity and write-before-read, the read wraps back
        // to the write position, so output tracks input.
        for i in 0..16 {
            let input = (i + 1) as f32;
            let out = delay.process(input);
            assert!(
                out.is_finite(),
                "Output must be finite at sample {i}, got {out}"
            );
        }
    }

    /// Verify delay set above capacity is clamped.
    #[test]
    fn test_delay_overcapacity_clamped() {
        let capacity = 4;
        let mut delay = DelayLine::new(capacity);
        delay.set_delay(1000.0);

        for i in 0..10 {
            let out = delay.process(i as f32);
            assert!(
                out.is_finite(),
                "Output must be finite when delay is clamped, got {out}"
            );
        }
    }

    /// Linear interpolation at fractional delay.
    #[test]
    fn test_delay_linear_interpolation() {
        let mut delay = DelayLine::new(16);
        delay.interpolation = Interpolation::Linear;
        delay.set_delay(1.5);

        delay.process(0.0);
        delay.process(1.0);
        let out = delay.process(0.0);
        assert!(
            (out - 0.5).abs() < 0.01,
            "Linear interpolation at frac=0.5 should be ~0.5, got {out}"
        );
    }

    /// Hermite interpolation at fractional delay.
    #[test]
    fn test_delay_hermite_interpolation() {
        let mut delay = DelayLine::new(16);
        delay.interpolation = Interpolation::Hermite;
        delay.set_delay(1.5);

        delay.process(0.0);
        delay.process(1.0);
        let out = delay.process(0.0);
        assert!(
            out > 0.0 && out < 1.5,
            "Hermite interpolation should produce value in range, got {out}"
        );
        assert!(out.is_finite(), "Output must be finite, got {out}");
    }

    /// No-interpolation mode should pick nearest sample.
    #[test]
    fn test_delay_no_interpolation() {
        let mut delay = DelayLine::new(16);
        delay.interpolation = Interpolation::None;
        delay.set_delay(1.0);

        delay.process(0.0);
        delay.process(1.0);
        let out = delay.process(0.0);
        assert_eq!(
            out, 1.0,
            "No-interpolation at integer delay should return exact sample, got {out}"
        );
    }

    /// Block processing should match sample-by-sample processing.
    #[test]
    fn test_delay_block_matches_sample() {
        let delay_samples = 3.0;
        let input = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];

        let mut delay1 = DelayLine::new(16);
        delay1.set_delay(delay_samples);
        let sample_out: Vec<f32> = input.iter().map(|&x| delay1.process(x)).collect();

        let mut delay2 = DelayLine::new(16);
        delay2.set_delay(delay_samples);
        let mut block_out = vec![0.0; input.len()];
        delay2.process_block(&input, &mut block_out);

        assert_eq!(
            sample_out, block_out,
            "Block and sample-by-sample should match"
        );
    }

    /// In-place block processing.
    #[test]
    fn test_delay_inplace_block() {
        let mut delay = DelayLine::new(16);
        delay.set_delay(2.0);

        let mut buf = [1.0, 2.0, 3.0, 4.0, 5.0];
        delay.process_block_inplace(&mut buf);

        assert_eq!(buf, [0.0, 0.0, 1.0, 2.0, 3.0]);
    }

    /// Wraparound stress test.
    #[test]
    fn test_delay_wraparound_stress() {
        let capacity = 4;
        let mut delay = DelayLine::new(capacity);
        delay.set_delay(3.0);

        let mut outputs = Vec::new();
        for i in 0..32 {
            outputs.push(delay.process(i as f32));
        }

        for (i, &output) in outputs.iter().enumerate().take(32).skip(3) {
            let expected = (i - 3) as f32;
            assert!(
                (output - expected).abs() < 0.01,
                "At sample {i}: expected {expected}, got {output}",
            );
        }
    }

    /// Verify `fill_simd` fills a buffer identically to a scalar fill.
    #[cfg(feature = "simd")]
    #[test]
    fn test_delay_fill_simd() {
        use super::fill_simd;

        // Test with a length that is not a multiple of 8
        let len = 19;
        let value = 0.42;

        let mut simd_buf = vec![0.0f32; len];
        fill_simd(&mut simd_buf, value);

        for (i, &v) in simd_buf.iter().enumerate() {
            assert!(
                (v - value).abs() < f32::EPSILON,
                "fill_simd mismatch at index {i}: got {v}, expected {value}"
            );
        }
    }

    /// Verify `mix_buffers_simd` matches a scalar wet/dry mix.
    #[cfg(feature = "simd")]
    #[test]
    fn test_mix_buffers_simd() {
        use super::mix_buffers_simd;

        let len = 19;
        let mix = 0.3;
        let dry: Vec<f32> = (0..len).map(|i| i as f32 * 0.1).collect();
        let wet: Vec<f32> = (0..len).map(|i| (len - i) as f32 * 0.2).collect();

        let mut simd_out = vec![0.0; len];
        mix_buffers_simd(&dry, &wet, &mut simd_out, mix);

        for i in 0..len {
            let expected = dry[i] * (1.0 - mix) + wet[i] * mix;
            assert!(
                (simd_out[i] - expected).abs() < 1e-6,
                "mix_buffers_simd mismatch at {i}: got {}, expected {expected}",
                simd_out[i]
            );
        }
    }

    #[test]
    fn test_delay_power_of_two_capacity_at_full_delay() {
        let capacity = 16;
        let mut delay = DelayLine::new(capacity);
        delay.set_delay(capacity as f32);

        // First `capacity` samples should read the initial zeroed delay line, NOT wrap to 0 delay.
        for i in 0..capacity {
            let out = delay.process((i + 1) as f32);
            assert!(
                out.abs() < 1e-6,
                "Sample {i} before delay line fills should be 0.0, got {out}"
            );
        }
        // Next samples should read the delayed sequence 1.0, 2.0, ...
        for i in 0..capacity {
            let out = delay.process(100.0 + i as f32);
            let expected = (i + 1) as f32;
            assert!(
                (out - expected).abs() < 1e-5,
                "Delayed sample {i} at full capacity should be {expected}, got {out}"
            );
        }
    }
}
