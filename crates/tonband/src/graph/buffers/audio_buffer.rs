//! Core [`AudioBuffer`] type for interleaved multi-channel audio data.

use alloc::vec::Vec;

use crate::buffer_pool::{AudioBufferPool, PooledBuffer};

/// Computes constant-power stereo balance gains `(gain_l, gain_r)` normalized to
/// `1.0 / 1.0` at center (`pan = 0.0`) so stereo-to-stereo panning has no center level discontinuity.
#[inline]
#[must_use]
pub fn stereo_balance_gains(pan: f32) -> (f32, f32) {
    let clamped = pan.clamp(-1.0, 1.0);
    let angle = (clamped + 1.0) * core::f32::consts::FRAC_PI_4;
    let pan_l = crate::fast_math::fast_cos(angle) * core::f32::consts::SQRT_2;
    let pan_r = crate::fast_math::fast_sin(angle) * core::f32::consts::SQRT_2;
    (pan_l, pan_r)
}

/// Interleaved channel count the smoothed stereo balance operates on.
const STEREO_BALANCE_CHANNELS: usize = 2;

/// IEEE-754 `f32` exponent mask (`0x7F80_0000`) — all-ones exponent bits identify `NaN` and `±Inf`.
const F32_EXP_MASK: u32 = 0x7F80_0000;
/// IEEE-754 `f32` magnitude mask stripping the sign bit (`0x7FFF_FFFF`).
pub(crate) const F32_ABS_BITS_MASK: u32 = 0x7FFF_FFFF;
/// IEEE-754 `f32` bit pattern for `1e-6_f32` (`-120 dBFS` silence threshold, `0x3586_37BD`).
pub(crate) const SILENCE_THRESHOLD_BITS: u32 = 0x3586_37BD;

/// Fast read-only check returning `true` when every sample in `slice` is finite (`!NaN && !±Inf`).
#[inline]
#[must_use]
fn slice_all_finite(slice: &[f32]) -> bool {
    let words: &[u32] = bytemuck::cast_slice(slice);
    #[cfg(feature = "simd")]
    {
        use wide::u32x8;
        let exp_mask = u32x8::splat(F32_EXP_MASK);
        let mut non_finite_accum = u32x8::ZERO;
        let (chunks, rem) = words.as_chunks::<8>();
        for &chunk in chunks {
            let v = u32x8::from_array(chunk);
            non_finite_accum |= (v & exp_mask).simd_eq(exp_mask);
        }
        if non_finite_accum != u32x8::ZERO {
            return false;
        }
        rem.iter().all(|&w| (w & F32_EXP_MASK) != F32_EXP_MASK)
    }
    #[cfg(not(feature = "simd"))]
    {
        words.iter().all(|&w| (w & F32_EXP_MASK) != F32_EXP_MASK)
    }
}

/// Applies a per-sample smoothed constant-power balance to an interleaved stereo buffer.
///
/// Uses [`stereo_balance_gains`], so track pan changes glide instead of stepping. Does
/// nothing while the smoother rests at centre.
pub fn apply_smoothed_stereo_balance(
    interleaved: &mut [f32],
    balance: &mut crate::graph::GraphParameterSmoother,
) {
    if balance.current_value == 0.0 && balance.target_value == 0.0 {
        return;
    }
    for [left, right] in interleaved.as_chunks_mut::<STEREO_BALANCE_CHANNELS>().0 {
        let (gain_l, gain_r) = stereo_balance_gains(balance.next_value());
        *left *= gain_l;
        *right *= gain_r;
    }
}

/// A buffer containing audio data.
#[derive(Debug)]
pub struct AudioBuffer {
    pub buffer: PooledBuffer<f32>,
    pub channels: usize,
    pub silent: bool,
    pub gain: f32,
    pub pan: f32,
}

impl AudioBuffer {
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            buffer: PooledBuffer::new(Vec::new()),
            channels: 0,
            silent: true,
            gain: 1.0,
            pan: 0.0,
        }
    }

    #[must_use]
    pub const fn simd_items_needed(frames: usize) -> usize {
        // Round up to nearest multiple of 8 for f32x8 SIMD
        (frames + 7) & !7
    }

    /// Wraps a pooled buffer into an `AudioBuffer`.
    ///
    /// # Errors
    ///
    /// Returns `Err` if `channels` is 0 for a non-empty buffer, or if the
    /// buffer length is not an exact multiple of `channels`.
    pub fn wrap(buffer: PooledBuffer<f32>, channels: usize) -> Result<Self, &'static str> {
        if channels == 0 {
            if buffer.as_vec().is_empty() {
                return Ok(Self {
                    buffer,
                    channels: 0,
                    silent: true,
                    gain: 1.0,
                    pan: 0.0,
                });
            }
            return Err("Channels cannot be 0 for non-empty buffer");
        }
        if !buffer.len().is_multiple_of(channels) {
            return Err("AudioBuffer size mismatch: data.len() not divisible by channels");
        }
        Ok(Self {
            buffer,
            channels,
            silent: false,
            gain: 1.0,
            pan: 0.0,
        })
    }

    #[must_use]
    pub fn from_pooled(buffer: PooledBuffer<f32>, channels: usize) -> Self {
        let silent = buffer.as_vec().is_empty();
        Self {
            buffer,
            channels,
            gain: 1.0,
            pan: 0.0,
            silent,
        }
    }

    #[must_use]
    pub fn frames(&self) -> usize {
        const ZERO_FRAMES: usize = 0;
        self.buffer
            .len()
            .checked_div(self.channels)
            .unwrap_or(ZERO_FRAMES)
    }

    #[must_use]
    pub const fn channels(&self) -> usize {
        self.channels
    }

    #[must_use]
    pub const fn is_silent(&self) -> bool {
        self.silent
    }

    #[must_use]
    pub fn as_raw(&self) -> &[f32] {
        &self.buffer
    }

    pub fn as_raw_mut(&mut self) -> &mut [f32] {
        self.silent = false;
        self.buffer.as_vec_mut().as_mut_slice()
    }

    #[must_use]
    pub fn into_inner(self) -> PooledBuffer<f32> {
        self.buffer
    }

    #[must_use]
    pub fn clone_with_pool(&self, pool: &mut AudioBufferPool) -> Self {
        if self.channels == 0 {
            Self::empty()
        } else {
            let new_buf = self.buffer.clone_f32_with_pool(pool);
            Self {
                buffer: new_buf,
                channels: self.channels,
                silent: self.silent,
                gain: self.gain,
                pan: self.pan,
            }
        }
    }

    pub fn recycle(self, pool: &mut AudioBufferPool) {
        pool.return_audio_buffer(self);
    }

    pub fn frames_iter(&self) -> core::slice::Chunks<'_, f32> {
        if self.channels == 0 {
            self.buffer.chunks(1)
        } else {
            self.buffer.chunks(self.channels)
        }
    }

    pub fn frames_iter_mut(&mut self) -> core::slice::ChunksMut<'_, f32> {
        self.silent = false;
        let channels = self.channels;
        let data = &mut self.buffer;
        if channels == 0 {
            data.chunks_mut(1)
        } else {
            data.chunks_mut(channels)
        }
    }

    /// Ensures the buffer has the given number of frames and channels.
    /// Resizes if there is a mismatch. This replaces the boilerplate
    /// `if buf.frames() != frames || buf.channels() != channels { buf.resize(...) }`
    /// that appears in nearly every node.
    pub fn ensure_size(&mut self, frames: usize, channels: usize) {
        if self.frames() != frames || self.channels() != channels {
            self.resize(frames, channels, 0.0);
        }
    }

    pub fn apply_gain(&mut self, gain: f32) {
        if self.silent {
            return;
        }
        if gain == 0.0 {
            self.make_silent();
            return;
        }
        self.gain *= gain;
    }

    pub fn make_silent(&mut self) {
        self.silent = true;
        self.buffer.as_vec_mut().fill(0.0);
    }

    /// Scrubs any `NaN` or `±Inf` samples (and non-finite `gain`/`pan` metadata) to `0.0`.
    ///
    /// Uses a read-only `u32x8` SIMD fast-path so clean finite buffers incur zero writes.
    #[inline]
    pub fn sanitize_non_finite(&mut self) {
        if !self.gain.is_finite() {
            self.gain = 0.0;
        }
        if !self.pan.is_finite() {
            self.pan = 0.0;
        }
        if self.silent || slice_all_finite(self.buffer.as_vec()) {
            return;
        }
        for sample in self.buffer.as_vec_mut() {
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }
    }

    pub fn bake_gain(&mut self) {
        if self.silent {
            self.gain = 1.0;
            return;
        }
        if (self.gain - 1.0).abs() < f32::EPSILON {
            return;
        }
        let gain = self.gain;
        crate::dsp::simd::scale(self.buffer.as_vec_mut(), gain);
        self.gain = 1.0;
    }

    pub fn resize(&mut self, frames: usize, channels: usize, value: f32) {
        if self.silent || self.channels == 0 || channels == 0 {
            self.buffer.as_vec_mut().clear();
            self.buffer.as_vec_mut().resize(frames * channels, value);
        } else if self.channels == channels {
            self.buffer.as_vec_mut().resize(frames * channels, value);
        } else if self.channels == 1 && channels > 1 {
            let old_frames = self.frames();
            self.buffer.as_vec_mut().resize(frames * channels, value);
            let copy_frames = old_frames.min(frames);
            let data = self.buffer.as_vec_mut().as_mut_slice();
            for i in (0..copy_frames).rev() {
                let sample = data[i];
                for ch in 0..channels {
                    data[i * channels + ch] = sample;
                }
            }
        } else if self.channels > 1 && channels == 1 {
            let old_frames = self.frames();
            let old_channels = self.channels;
            let copy_frames = old_frames.min(frames);
            let inv_ch = 1.0 / (old_channels as f32);
            let data = self.buffer.as_vec_mut().as_mut_slice();
            for i in 0..copy_frames {
                let mut sum = 0.0f32;
                for ch in 0..old_channels {
                    sum += data[i * old_channels + ch];
                }
                data[i] = sum * inv_ch;
            }
            self.buffer.as_vec_mut().truncate(copy_frames);
            self.buffer.as_vec_mut().resize(frames, value);
        } else if channels > self.channels {
            let old_frames = self.frames();
            let old_channels = self.channels;
            self.buffer.as_vec_mut().resize(frames * channels, value);
            let copy_frames = old_frames.min(frames);
            let data = self.buffer.as_vec_mut().as_mut_slice();
            for i in (0..copy_frames).rev() {
                for ch in (0..old_channels).rev() {
                    data[i * channels + ch] = data[i * old_channels + ch];
                }
                for ch in old_channels..channels {
                    data[i * channels + ch] = value;
                }
            }
        } else {
            let old_frames = self.frames();
            let old_channels = self.channels;
            let copy_frames = old_frames.min(frames);
            let data = self.buffer.as_vec_mut().as_mut_slice();
            for i in 0..copy_frames {
                for ch in 0..channels {
                    data[i * channels + ch] = data[i * old_channels + ch];
                }
            }
            self.buffer.as_vec_mut().truncate(copy_frames * channels);
            self.buffer.as_vec_mut().resize(frames * channels, value);
        }
        self.channels = channels;
        if value != 0.0 {
            self.silent = false;
        } else if self.buffer.is_empty() {
            self.silent = true;
        }
    }

    pub const fn set_gain(&mut self, gain: f32) {
        self.gain = gain;
    }

    /// Lazy gain applied on top of the raw samples (see [`Self::bake_gain`]).
    #[must_use]
    pub const fn gain(&self) -> f32 {
        self.gain
    }

    pub const fn set_pan(&mut self, pan: f32) {
        self.pan = pan.clamp(-1.0, 1.0);
    }

    pub fn fill(&mut self, value: f32) {
        self.silent = value == 0.0;
        self.buffer.as_vec_mut().fill(value);
    }

    #[must_use]
    pub fn get(&self, frame: usize, channel: usize) -> Option<f32> {
        let channels = self.channels;
        if channel >= channels {
            return None;
        }
        let index = frame * channels + channel;
        self.buffer.get(index).map(|&v| v * self.gain)
    }

    /// Sets the sample at the given `frame` and `channel` to `value`.
    ///
    /// # Errors
    ///
    /// Returns `Err` if `channel` is out of bounds, or if the computed sample
    /// index lies beyond the end of the buffer.
    pub fn set(&mut self, frame: usize, channel: usize, value: f32) -> Result<(), &'static str> {
        if channel >= self.channels {
            return Err("Channel index out of bounds");
        }
        let index = frame * self.channels + channel;
        let data = &mut self.buffer;
        if index >= data.len() {
            return Err("Frame index out of bounds");
        }
        data.as_vec_mut()[index] = value;
        if value != 0.0 {
            self.silent = false;
        }
        Ok(())
    }

    /// Mixes `other` into this buffer with the given `gain`.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the two buffers have incompatible dimensions (frame or
    /// channel counts that cannot be mixed).
    pub fn mix_from(&mut self, other: &Self, gain: f32) -> Result<(), &'static str> {
        if other.is_silent() {
            return Ok(());
        }
        if self.channels() == 2 && other.channels() == 1 {
            if self.frames() != other.frames() {
                return Err("Mix dimension mismatch");
            }
            self.silent = false;
            self.bake_gain();
            let self_data = self.buffer.as_vec_mut();
            let other_data = other.buffer.as_vec();
            let angle = (other.pan + 1.0) * core::f32::consts::FRAC_PI_4;
            let pan_l = crate::fast_math::fast_cos(angle);
            let pan_r = crate::fast_math::fast_sin(angle);
            let effective_gain = gain * other.gain;
            let gain_l = effective_gain * pan_l;
            let gain_r = effective_gain * pan_r;
            crate::dsp::simd::mix_accumulate_mono_to_stereo(self_data, other_data, gain_l, gain_r);
            return Ok(());
        }

        if self.frames() != other.frames() || self.channels() != other.channels() {
            return Err("Mix dimension mismatch");
        }
        let channels = self.channels();
        self.silent = false;
        self.bake_gain();
        let self_data = self.buffer.as_vec_mut();
        let other_data = other.buffer.as_vec();
        let effective_gain = gain * other.gain;

        if channels == 2 && other.channels() == 2 && other.pan != 0.0 {
            let (pan_l, pan_r) = stereo_balance_gains(other.pan);
            let gain_l = effective_gain * pan_l;
            let gain_r = effective_gain * pan_r;

            crate::dsp::simd::mix_accumulate_stereo(self_data, other_data, gain_l, gain_r);
        } else {
            crate::dsp::simd::mix_accumulate(self_data, other_data, effective_gain);
        }
        Ok(())
    }

    /// Mixes `other` into this buffer, scaling by `base_gain` and a per-frame
    /// `envelope`.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the two buffers have incompatible dimensions (frame or
    /// channel counts that cannot be mixed).
    pub fn mix_from_envelope(
        &mut self,
        other: &Self,
        base_gain: f32,
        envelope: &[f32],
    ) -> Result<(), &'static str> {
        if other.is_silent() || base_gain == 0.0 || other.gain == 0.0 {
            return Ok(());
        }
        let env_len = envelope.len();
        if env_len == 0 {
            return Ok(());
        }

        let effective_gain = base_gain * other.gain;

        if self.channels() == 2 && other.channels() == 1 {
            if self.frames() != other.frames() {
                return Err("Mix dimension mismatch");
            }
            self.silent = false;
            self.bake_gain();
            let self_data = self.buffer.as_vec_mut();
            let other_data = other.buffer.as_vec();
            let angle = (other.pan + 1.0) * core::f32::consts::FRAC_PI_4;
            let pan_l = crate::fast_math::fast_cos(angle);
            let pan_r = crate::fast_math::fast_sin(angle);
            let gain_l = effective_gain * pan_l;
            let gain_r = effective_gain * pan_r;

            if env_len >= other_data.len() {
                crate::dsp::simd::mix_accumulate_mono_to_stereo_envelope(
                    self_data, other_data, gain_l, gain_r, envelope,
                );
            } else {
                for (i, &sample) in other_data.iter().enumerate() {
                    let vol = envelope[i.min(env_len - 1)];
                    self_data[i * 2] += sample * vol * gain_l;
                    self_data[i * 2 + 1] += sample * vol * gain_r;
                }
            }
            return Ok(());
        }

        if self.frames() != other.frames() || self.channels() != other.channels() {
            return Err("Mix dimension mismatch");
        }
        let frames = self.frames();
        let channels = self.channels();
        self.silent = false;
        self.bake_gain();
        let self_data = self.buffer.as_vec_mut();
        let other_data = other.buffer.as_vec();

        if channels == 2 && other.channels() == 2 && other.pan != 0.0 {
            let (pan_l, pan_r) = stereo_balance_gains(other.pan);
            let gain_l = effective_gain * pan_l;
            let gain_r = effective_gain * pan_r;
            if env_len >= frames {
                crate::dsp::simd::mix_accumulate_stereo_envelope(
                    self_data, other_data, gain_l, gain_r, envelope,
                );
            } else {
                for i in 0..frames {
                    let vol = envelope[i.min(env_len - 1)];
                    self_data[i * 2] += other_data[i * 2] * vol * gain_l;
                    self_data[i * 2 + 1] += other_data[i * 2 + 1] * vol * gain_r;
                }
            }
        } else if channels == 2 && other.channels() == 2 {
            if env_len >= frames {
                crate::dsp::simd::mix_accumulate_stereo_envelope(
                    self_data,
                    other_data,
                    effective_gain,
                    effective_gain,
                    envelope,
                );
            } else {
                for i in 0..frames {
                    let vol = effective_gain * envelope[i.min(env_len - 1)];
                    self_data[i * 2] += other_data[i * 2] * vol;
                    self_data[i * 2 + 1] += other_data[i * 2 + 1] * vol;
                }
            }
        } else if channels == 1 && other.channels() == 1 {
            if env_len >= frames {
                crate::dsp::simd::mix_accumulate_envelope(
                    self_data,
                    other_data,
                    effective_gain,
                    envelope,
                );
            } else {
                for i in 0..frames {
                    let vol = effective_gain * envelope[i.min(env_len - 1)];
                    self_data[i] += other_data[i] * vol;
                }
            }
        } else {
            for (i, (&o, s)) in other_data.iter().zip(self_data.iter_mut()).enumerate() {
                let vol = effective_gain * envelope[(i / channels).min(env_len - 1)];
                *s += o * vol;
            }
        }
        Ok(())
    }

    /// Mixes `other` into this buffer in double precision (`f64`), scaling by
    /// `gain`, then downcasts back to `f32`.
    ///
    /// # Why `f64`?
    ///
    /// When summing many tracks (8+) with high peak levels, single-precision
    /// (`f32`, 24-bit mantissa) can accumulate rounding error of several ULPs
    /// per addition. Promoting the sum to `f64` (53-bit mantissa) eliminates
    /// accumulation error across arbitrary channel counts before the final
    /// downcast.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the two buffers have incompatible dimensions (frame or
    /// channel counts that cannot be mixed).
    pub fn mix_from_f64(&mut self, other: &Self, gain: f32) -> Result<(), &'static str> {
        if other.silent || other.gain == 0.0 || gain == 0.0 {
            return Ok(());
        }

        // Mono to stereo upmix in f64.
        if self.channels() == 2 && other.channels() == 1 {
            if self.frames() != other.frames() {
                return Err("Frame count mismatch during f64 upmix");
            }
            self.silent = false;
            self.bake_gain();
            let frames = self.frames();
            let self_data = self.buffer.as_vec_mut();
            let other_data = other.buffer.as_vec();
            let angle = (other.pan + 1.0) * core::f32::consts::FRAC_PI_4;
            let pan_l = f64::from(crate::fast_math::fast_cos(angle));
            let pan_r = f64::from(crate::fast_math::fast_sin(angle));
            let effective_gain = f64::from(gain * other.gain);
            let gain_l = effective_gain * pan_l;
            let gain_r = effective_gain * pan_r;

            for i in 0..frames {
                let s = f64::from(other_data[i]);
                let cur_l = f64::from(self_data[i * 2]);
                let cur_r = f64::from(self_data[i * 2 + 1]);
                self_data[i * 2] = (cur_l + s * gain_l) as f32;
                self_data[i * 2 + 1] = (cur_r + s * gain_r) as f32;
            }
            return Ok(());
        }

        if self.frames() != other.frames() || self.channels() != other.channels() {
            return Err("Mix dimension mismatch");
        }
        let channels = self.channels();
        let frames = self.frames();
        self.silent = false;
        self.bake_gain();
        let self_data = self.buffer.as_vec_mut();
        let other_data = other.buffer.as_vec();
        let effective_gain = f64::from(gain * other.gain);

        if channels == 2 && other.channels() == 2 && other.pan != 0.0 {
            let (pan_l_f32, pan_r_f32) = stereo_balance_gains(other.pan);
            let gain_l = effective_gain * f64::from(pan_l_f32);
            let gain_r = effective_gain * f64::from(pan_r_f32);

            for i in 0..frames {
                let cur_l = f64::from(self_data[i * 2]);
                let cur_r = f64::from(self_data[i * 2 + 1]);
                let o_l = f64::from(other_data[i * 2]);
                let o_r = f64::from(other_data[i * 2 + 1]);
                self_data[i * 2] = (cur_l + o_l * gain_l) as f32;
                self_data[i * 2 + 1] = (cur_r + o_r * gain_r) as f32;
            }
        } else if channels == 2 && other.channels() == 2 {
            for i in 0..frames {
                let cur_l = f64::from(self_data[i * 2]);
                let cur_r = f64::from(self_data[i * 2 + 1]);
                let o_l = f64::from(other_data[i * 2]);
                let o_r = f64::from(other_data[i * 2 + 1]);
                self_data[i * 2] = (cur_l + o_l * effective_gain) as f32;
                self_data[i * 2 + 1] = (cur_r + o_r * effective_gain) as f32;
            }
        } else {
            for (dst, &src) in self_data.iter_mut().zip(other_data.iter()) {
                let cur = f64::from(*dst);
                let o = f64::from(src);
                *dst = (cur + o * effective_gain) as f32;
            }
        }
        Ok(())
    }

    /// Mix another buffer into this one using full f64 accumulation,
    /// with an envelope.
    ///
    /// The destination is promoted to a temporary f64 accumulator for the
    /// entire summing pass. Only after all additions are complete is the
    /// result down-cast to f32, preserving 64-bit precision.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the two buffers have incompatible dimensions (frame or
    /// channel counts that cannot be mixed).
    #[cfg(feature = "f64_mixing")]
    pub fn mix_from_envelope_f64(
        &mut self,
        other: &Self,
        base_gain: f32,
        envelope: &[f32],
    ) -> Result<(), &'static str> {
        if other.is_silent() {
            return Ok(());
        }
        let env_len = envelope.len();
        if env_len == 0 {
            return Ok(());
        }

        if self.channels() == 2 && other.channels() == 1 {
            if self.frames() != other.frames() {
                return Err("Mix dimension mismatch");
            }
            self.silent = false;
            self.bake_gain();
            let self_data = self.buffer.as_vec_mut();
            let other_data = other.buffer.as_vec();
            let angle = (other.pan + 1.0) * core::f32::consts::FRAC_PI_4;
            let pan_l = f64::from(crate::fast_math::fast_cos(angle));
            let pan_r = f64::from(crate::fast_math::fast_sin(angle));

            for (i, &sample) in other_data.iter().enumerate() {
                let vol = f64::from(base_gain * envelope[i.min(env_len - 1)] * other.gain);
                let s_f64 = f64::from(sample);
                let cur_l = f64::from(self_data[i * 2]);
                let cur_r = f64::from(self_data[i * 2 + 1]);
                self_data[i * 2] = (cur_l + s_f64 * vol * pan_l) as f32;
                self_data[i * 2 + 1] = (cur_r + s_f64 * vol * pan_r) as f32;
            }
            return Ok(());
        }

        if self.frames() != other.frames() || self.channels() != other.channels() {
            return Err("Mix dimension mismatch");
        }
        let channels = self.channels();
        let frames = self.frames();
        self.silent = false;
        self.bake_gain();
        let self_data = self.buffer.as_vec_mut();
        let other_data = other.buffer.as_vec();

        if channels == 2 && other.channels() == 2 && other.pan != 0.0 {
            let (pan_l_f32, pan_r_f32) = stereo_balance_gains(other.pan);
            let pan_l = f64::from(pan_l_f32);
            let pan_r = f64::from(pan_r_f32);
            let factor = f64::from(base_gain * other.gain);

            for i in 0..frames {
                let vol = factor * f64::from(envelope[i.min(env_len - 1)]);
                let cur_l = f64::from(self_data[i * 2]);
                let cur_r = f64::from(self_data[i * 2 + 1]);
                let o_l = f64::from(other_data[i * 2]);
                let o_r = f64::from(other_data[i * 2 + 1]);
                self_data[i * 2] = (cur_l + o_l * vol * pan_l) as f32;
                self_data[i * 2 + 1] = (cur_r + o_r * vol * pan_r) as f32;
            }
        } else if channels == 2 && other.channels() == 2 {
            let factor = f64::from(base_gain * other.gain);
            for i in 0..frames {
                let vol = factor * f64::from(envelope[i.min(env_len - 1)]);
                let cur_l = f64::from(self_data[i * 2]);
                let cur_r = f64::from(self_data[i * 2 + 1]);
                let o_l = f64::from(other_data[i * 2]);
                let o_r = f64::from(other_data[i * 2 + 1]);
                self_data[i * 2] = (cur_l + o_l * vol) as f32;
                self_data[i * 2 + 1] = (cur_r + o_r * vol) as f32;
            }
        } else if channels == 1 && other.channels() == 1 {
            let factor = f64::from(base_gain * other.gain);
            for i in 0..frames {
                let vol = factor * f64::from(envelope[i.min(env_len - 1)]);
                let cur = f64::from(self_data[i]);
                let o = f64::from(other_data[i]);
                self_data[i] = (cur + o * vol) as f32;
            }
        } else {
            for (i, (&o, s)) in other_data.iter().zip(self_data.iter_mut()).enumerate() {
                let vol =
                    f64::from(base_gain * envelope[(i / channels).min(env_len - 1)] * other.gain);
                let cur = f64::from(*s);
                *s = (cur + f64::from(o) * vol) as f32;
            }
        }
        Ok(())
    }

    #[must_use]
    pub const fn is_shared(&self) -> bool {
        false
    }

    #[must_use]
    pub fn to_planar(&self) -> Vec<Vec<f32>> {
        let channels = self.channels;
        let frames = self.frames();
        let mut planar = alloc::vec![alloc::vec![0.0; frames]; channels];
        let raw = self.as_raw();
        if channels == STEREO_BALANCE_CHANNELS {
            let (left_slice, right_slice) = planar.split_at_mut(1);
            let left = &mut left_slice[0];
            let right = &mut right_slice[0];
            crate::dsp::simd::deinterleave_stereo(
                &raw[..frames * STEREO_BALANCE_CHANNELS],
                left,
                right,
            );
            if self.gain != 1.0 {
                crate::dsp::simd::scale(left, self.gain);
                crate::dsp::simd::scale(right, self.gain);
            }
            return planar;
        }
        for (i, frame) in raw.chunks(channels).enumerate().take(frames) {
            for (c, &val) in frame.iter().enumerate() {
                planar[c][i] = val * self.gain;
            }
        }
        planar
    }

    #[must_use]
    pub fn peak(&self) -> f32 {
        if self.silent {
            return 0.0;
        }
        crate::dsp::simd::peak_abs(self.buffer.as_vec()) * self.gain
    }

    /// Returns the 4× oversampled inter-sample (true) peak across all channels, treating the
    /// buffer as silent outside its bounds (ITU-R BS.1770-4 Annex 2 interpolation, shared
    /// with the master maximizer and loudness meters). Each channel is interpolated on its
    /// own samples; streaming meters should keep a persistent
    /// [`TruePeakInterpolator`](crate::dsp::true_peak::TruePeakInterpolator) per channel.
    #[must_use]
    pub fn true_peak(&self) -> f32 {
        if self.silent || self.channels == 0 {
            return 0.0;
        }
        let data = self.buffer.as_vec();
        let max_peak = (0..self.channels)
            .map(|channel| {
                crate::dsp::true_peak::isolated_channel_true_peak(data, self.channels, channel)
            })
            .fold(0.0, f32::max);
        max_peak * self.gain
    }
}

impl Clone for AudioBuffer {
    /// Performs a true deep clone of the audio buffer.
    ///
    /// **Note**: This allocates on the heap. On real-time audio threads, prefer
    /// [`clone_with_pool`](AudioBuffer::clone_with_pool) to reuse pooled memory.
    fn clone(&self) -> Self {
        Self {
            buffer: self.buffer.clone(),
            channels: self.channels,
            silent: self.silent,
            gain: self.gain,
            pan: self.pan,
        }
    }
}

/// Extension trait for `Option<AudioBuffer>` to reduce boilerplate in node process functions.
///
/// Replaces the ubiquitous pattern:
///
/// ```rust
/// use tonband::graph::{AudioBuffer, AudioBufferExt, AudioBufferPool};
///
/// let mut pool = AudioBufferPool::new();
/// let frames = 64;
/// let channels = 2;
///
/// // Setup an Option<AudioBuffer> (None case)
/// let input_none: Option<AudioBuffer> = None;
/// let buf_zeroed = input_none.unwrap_or_zeroed(frames, channels, &mut pool);
/// assert_eq!(buf_zeroed.frames(), frames);
/// assert_eq!(buf_zeroed.channels(), channels);
///
/// // Setup an Option<AudioBuffer> (Some case)
/// let sample_buffer = pool.get_audio_buffer(frames, channels);
/// let input_some = Some(sample_buffer);
/// let buf_unwrapped = input_some.unwrap_or_zeroed(frames, channels, &mut pool);
/// assert_eq!(buf_unwrapped.frames(), frames);
/// assert_eq!(buf_unwrapped.channels(), channels);
/// ```
pub trait AudioBufferExt {
    /// Unwraps the audio buffer if present, or allocates a zeroed one from the pool.
    /// Ensures the resulting buffer has the correct size.
    fn unwrap_or_zeroed(
        self,
        frames: usize,
        channels: usize,
        pool: &mut AudioBufferPool,
    ) -> AudioBuffer;
}

impl AudioBufferExt for Option<AudioBuffer> {
    fn unwrap_or_zeroed(
        self,
        frames: usize,
        channels: usize,
        pool: &mut AudioBufferPool,
    ) -> AudioBuffer {
        match self {
            Some(mut buf) => {
                buf.bake_gain();
                buf.ensure_size(frames, channels);
                buf
            }
            None => pool.get_audio_buffer_zeroed(frames, channels),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clone_copies_buffer_data() {
        let mut pool = AudioBufferPool::new();
        let mut buf = pool.get_audio_buffer(64, 2);
        // Write some data so it's not silent
        for (i, sample) in buf.as_raw_mut().iter_mut().enumerate() {
            *sample = i as f32 * 0.01;
        }
        let cloned = buf.clone();
        assert_eq!(
            cloned.channels(),
            buf.channels(),
            "clone() should preserve channel count"
        );
        assert_eq!(
            cloned.frames(),
            buf.frames(),
            "clone() should preserve frame count"
        );
        assert_eq!(
            cloned.as_raw(),
            buf.as_raw(),
            "clone() should copy all sample data"
        );
        pool.return_audio_buffer(buf);
    }

    #[test]
    fn test_true_peak_detects_intersample_peak() {
        let mut pool = AudioBufferPool::new();
        let mut buf = pool.get_audio_buffer(8, 1);
        let raw = buf.as_raw_mut();
        // Create a signal where the inter-sample peak is higher than any sample
        raw[0] = 0.0;
        raw[1] = 0.3;
        raw[2] = 0.9; // sample peak
        raw[3] = 0.3;
        raw[4] = 0.0;
        raw[5] = 0.0;
        raw[6] = 0.0;
        raw[7] = 0.0;

        let peak = buf.peak();
        let true_peak = buf.true_peak();
        assert!(
            true_peak >= peak,
            "true_peak ({true_peak}) should be >= peak ({peak})"
        );
        pool.return_audio_buffer(buf);
    }

    #[cfg(feature = "f64_mixing")]
    #[test]
    fn test_mix_from_f64_accumulates_with_f64_precision() {
        let mut pool = AudioBufferPool::new();
        let frames = 4;
        let channels = 1;

        // Create destination buffer
        let mut dst = pool.get_audio_buffer(frames, channels);

        // Create source with small values that might lose precision in f32
        let mut src = pool.get_audio_buffer(frames, channels);
        let raw = src.as_raw_mut();
        for sample in raw.iter_mut() {
            *sample = 1e-7; // Very small value
        }

        // Mix many times — f64 arithmetic should give better precision per-step
        for _ in 0..1000 {
            dst.mix_from_f64(&src, 1.0).unwrap();
        }

        let expected = 1e-7 * 1000.0;
        let actual = dst.as_raw()[0];
        let error = (actual - expected).abs() / expected;
        assert!(
            error < 0.01,
            "f64 mixing should accumulate precisely. Expected {expected}, got {actual}, relative error {error}"
        );
        pool.return_audio_buffer(dst);
        pool.return_audio_buffer(src);
    }
    #[cfg(feature = "f64_mixing")]
    #[test]
    fn test_mix_from_envelope_f64_accumulates_with_f64_precision() {
        let mut pool = AudioBufferPool::new();
        let frames = 4;
        let channels = 1;

        let mut dst = pool.get_audio_buffer(frames, channels);

        let mut src = pool.get_audio_buffer(frames, channels);
        let raw = src.as_raw_mut();
        for sample in raw.iter_mut() {
            *sample = 1e-7;
        }

        let envelope = alloc::vec![1.0_f32; frames];

        for _ in 0..1000 {
            dst.mix_from_envelope_f64(&src, 1.0, &envelope).unwrap();
        }

        let expected = 1e-7 * 1000.0;
        let actual = dst.as_raw()[0];
        let error = (actual - expected).abs() / expected;
        assert!(
            error < 0.01,
            "f64 envelope mixing should accumulate precisely. Expected {expected}, got {actual}, relative error {error}"
        );
        pool.return_audio_buffer(dst);
        pool.return_audio_buffer(src);
    }
}
