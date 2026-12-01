use alloc::vec::Vec;

use audio_engine_macros::audio_node;
#[cfg(feature = "simd")]
use wide::f32x8;

use crate::graph::{AudioBufferPool, DataValue, ProcessContext};

#[audio_node]
#[node(name = "Amplifier", doc = "docs/modules/amplifier.md")]
#[inputs(
    in_signal(Audio, Midi, Control, required, doc = "Audio input signal."),
    gain(Control, Audio, min = 0.0, max = 4.0, default = 1.0, label = "Gain", doc = "Gain modulation (multiplier)."),
    pan(Control, Audio, min = -1.0, max = 1.0, default = 0.0, label = "Pan", doc = "Pan modulation (-1 to 1).")
)]
#[outputs(out(Audio, required, doc = "Processed stereo audio output."))]
#[derive(Debug)]
pub struct AmplifierNode {
    /// The base gain factor (multiplier).
    pub gain: f32,
    /// The base pan position (-1.0 for full left, 1.0 for full right).
    pub pan: f32,
    /// Smoother for gain parameters to prevent clicks.
    pub gain_smoother: crate::graph::GraphParameterSmoother,
    /// Smoother for pan parameters (5.0 ms) to prevent stereo balance zipper clicks.
    pub pan_smoother: crate::graph::GraphParameterSmoother,
    /// Whether the node has been initialized with a sample rate.
    pub initialized: bool,
    /// Cached index for the pan parameter.
    pub pan_idx: Option<usize>,
    /// Cached index for the gain parameter.
    pub gain_idx: Option<usize>,
}

impl Default for AmplifierNode {
    fn default() -> Self {
        Self {
            gain: 1.0,
            pan: 0.0,
            gain_smoother: crate::graph::GraphParameterSmoother::with_time_ms(1.0, 5.0),
            pan_smoother: crate::graph::GraphParameterSmoother::with_time_ms(0.0, 5.0),
            initialized: false,
            pan_idx: None,
            gain_idx: None,
        }
    }
}

impl AmplifierNode {
    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::Custom(state_any) = message
            && let Some(state) = state_any.as_any().downcast_ref::<AmplifierState>()
        {
            crate::logging::debug!(
                "Amplifier handle_message_impl overwriting pan to {}",
                state.pan
            );
            self.gain = state.gain;
            self.pan = state.pan;
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: AmplifierNodeInputs,
        outputs: &mut AmplifierNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        self.gain = inputs.gain.base();
        self.pan = inputs.pan.base();

        let _guard = crate::dsp::ScopedFlushDenormal::new();

        let mut audio_buf = match inputs.in_signal {
            Some(DataValue::Audio(mut b)) => {
                if b.frames() != frames {
                    b.resize(frames, b.channels(), 0.0);
                }
                b
            }
            Some(other) => {
                other.recycle(pool);
                pool.get_audio_buffer_zeroed(frames, context.channels)
            }
            None => pool.get_audio_buffer_zeroed(frames, context.channels),
        };

        let sr = crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);
        self.gain_smoother.set_sample_rate(sr);
        self.pan_smoother.set_sample_rate(sr);

        // --- 1. Gain & Pan Smoother Initialization ---
        if self.initialized {
            self.gain_smoother.set_target(self.gain);
            self.pan_smoother.set_target(self.pan);
        } else {
            self.gain_smoother.reset(self.gain);
            self.pan_smoother.reset(self.pan);
            self.initialized = true;
        }
        self.apply_smoothed_gain(
            &mut audio_buf,
            inputs.gain.as_option_slice(),
            frames,
            pool,
            context,
        );

        // --- 2. Panning ---
        self.apply_panning(
            &mut audio_buf,
            inputs.pan.as_option_slice(),
            frames,
            pool,
            context,
        );

        audio_buf.bake_gain();
        outputs.set_out(audio_buf, pool);
    }

    /// Resets the internal gain and pan smoothers and initialization flag while preserving parameters.
    pub const fn reset_impl(&mut self) {
        self.gain_smoother.reset(self.gain);
        self.pan_smoother.reset(self.pan);
        self.initialized = false;
    }

    fn apply_smoothed_gain(
        &mut self,
        buffer: &mut crate::graph::AudioBuffer,
        gain_mod: Option<&[f32]>,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let gain_slice = gain_mod.or_else(|| context.param_slice(Self::PARAM_IDX_GAIN));

        if gain_slice.is_none()
            && (self.gain_smoother.current_value - self.gain_smoother.target_value).abs() < 1e-5
        {
            let effective_gain = self.gain_smoother.target_value.max(0.0);
            if (effective_gain - 1.0).abs() > f32::EPSILON {
                buffer.apply_gain(effective_gain);
            }
            self.gain_smoother.current_value = self.gain_smoother.target_value;
            return;
        }

        let mut gain_buf = pool.get_audio_buffer(frames, 1);
        self.fill_gain_buffer(&mut gain_buf, gain_slice, frames);
        apply_gain_to_buffer(buffer, &gain_buf, frames);
        pool.return_audio_buffer(gain_buf);
    }

    /// Fills the gain buffer from a modulation slice or smoother.
    fn fill_gain_buffer(
        &mut self,
        gain_buf: &mut crate::graph::AudioBuffer,
        gain_slice: Option<&[f32]>,
        frames: usize,
    ) {
        if let Some(slice) = gain_slice {
            if frames == 0 {
                return;
            }
            let len = slice.len().min(frames);
            gain_buf.as_raw_mut()[..len].copy_from_slice(&slice[..len]);
            if len < frames {
                gain_buf.as_raw_mut()[len..frames].fill(slice.last().copied().unwrap_or(self.gain));
            }
            self.gain_smoother.current_value = gain_buf.as_raw()[frames - 1];
            self.gain_smoother.target_value = self.gain_smoother.current_value;
        } else {
            self.gain_smoother.set_target(self.gain);
            for out in gain_buf.as_raw_mut().iter_mut().take(frames) {
                *out = self.gain_smoother.next_value();
            }
        }
    }

    fn apply_panning(
        &mut self,
        buf: &mut crate::graph::AudioBuffer,
        pan_mod: Option<&[f32]>,
        frames: usize,
        _pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let pan_slice = pan_mod.or_else(|| context.param_slice(Self::PARAM_IDX_PAN));
        let has_dynamic_pan = pan_mod.is_some();
        let in_channels = buf.channels();

        if in_channels == 1 && !has_dynamic_pan && pan_slice.is_none() && context.channels == 1 {
            self.pan_smoother.advance_n(frames);
            buf.set_pan(self.pan_smoother.current_value);
            return;
        }

        let channels = context.channels;
        if in_channels != channels {
            buf.resize(frames, channels, 0.0);
        }

        if buf.is_silent() || channels != 2 {
            self.pan_smoother.advance_n(frames);
            return;
        }

        let is_mono_upmix = in_channels == 1;
        let is_static_pan = !has_dynamic_pan && pan_slice.is_none();
        if is_static_pan {
            if (self.pan_smoother.current_value - self.pan_smoother.target_value).abs() < 1e-6 {
                self.pan_smoother.current_value = self.pan_smoother.target_value;
                let settled_pan = self.pan_smoother.current_value;
                if !is_mono_upmix && settled_pan.abs() <= f32::EPSILON {
                    return;
                }
                Self::apply_static_stereo_pan(buf, settled_pan, frames, is_mono_upmix);
            } else {
                for frame in buf.frames_iter_mut().take(frames) {
                    let cur_pan = self.pan_smoother.next_value();
                    let (left_gain, right_gain) = Self::compute_pan_gains(cur_pan, is_mono_upmix);
                    frame[0] *= left_gain;
                    frame[1] *= right_gain;
                }
            }
        } else {
            Self::apply_dynamic_stereo_pan(
                buf,
                self.pan,
                pan_mod,
                pan_slice,
                frames,
                is_mono_upmix,
            );
            if frames > 0 {
                let end_pan = if let Some(b) = pan_mod {
                    self.pan + b.get(frames - 1).copied().unwrap_or(0.0)
                } else if let Some(s) = pan_slice {
                    s.get(frames - 1).copied().unwrap_or(self.pan)
                } else {
                    self.pan
                };
                self.pan_smoother.reset(end_pan.clamp(-1.0, 1.0));
            }
        }
    }

    /// Computes `(left_gain, right_gain)` for a clamped pan value `p` in `[-1.0, 1.0]`.
    ///
    /// - For a mono-to-stereo upmix (`is_mono_upmix == true`), applies the equal-power mono pan law
    ///   `cos((p + 1) * pi/4), sin((p + 1) * pi/4)` so total acoustic power `L^2 + R^2 = 1.0`.
    /// - For an already-stereo input (`is_mono_upmix == false`), applies a cosine stereo balance
    ///   taper that is `1.0 / 1.0` (`0.0 dB` unity) at center (`p = 0.0`) and smoothly attenuates
    ///   the opposite channel to `0.0` at hard left/right (`p = ±1.0`) without boosting above 0 dB.
    #[inline(always)]
    fn compute_pan_gains(pan: f32, is_mono_upmix: bool) -> (f32, f32) {
        let p = pan.clamp(-1.0, 1.0);
        if is_mono_upmix {
            let angle = (p + 1.0) * core::f32::consts::FRAC_PI_4;
            (
                crate::fast_math::fast_cos(angle),
                crate::fast_math::fast_sin(angle),
            )
        } else if p < 0.0 {
            (
                1.0,
                crate::fast_math::fast_cos(-p * core::f32::consts::FRAC_PI_2),
            )
        } else if p > 0.0 {
            (
                crate::fast_math::fast_cos(p * core::f32::consts::FRAC_PI_2),
                1.0,
            )
        } else {
            (1.0, 1.0)
        }
    }

    /// Applies panning with a fixed pan position across all frames.
    fn apply_static_stereo_pan(
        buf: &mut crate::graph::AudioBuffer,
        pan: f32,
        frames: usize,
        is_mono_upmix: bool,
    ) {
        let (left_gain, right_gain) = Self::compute_pan_gains(pan, is_mono_upmix);

        #[cfg(feature = "simd")]
        let mut i = 0;
        #[cfg(not(feature = "simd"))]
        let i = 0;

        #[cfg(feature = "simd")]
        {
            let raw = buf.as_raw_mut();
            let mut g_arr = [0.0; 8];
            for k in 0..4 {
                g_arr[k * 2] = left_gain;
                g_arr[k * 2 + 1] = right_gain;
            }
            let g_vec = f32x8::from(g_arr);

            while i + 4 <= frames {
                let mut b_arr = [0.0; 8];
                b_arr.copy_from_slice(&raw[i * 2..i * 2 + 8]);
                let b_vec = f32x8::from(b_arr);
                let res = b_vec * g_vec;
                let res_arr: [f32; 8] = res.into();
                raw[i * 2..i * 2 + 8].copy_from_slice(&res_arr);
                i += 4;
            }
        }

        for frame in buf.frames_iter_mut().take(frames).skip(i) {
            frame[0] *= left_gain;
            frame[1] *= right_gain;
        }
    }

    /// Applies panning with per-frame pan modulation.
    fn apply_dynamic_stereo_pan(
        buf: &mut crate::graph::AudioBuffer,
        base_pan: f32,
        pan_mod: Option<&[f32]>,
        pan_slice: Option<&[f32]>,
        frames: usize,
        is_mono_upmix: bool,
    ) {
        #[cfg(feature = "simd")]
        let mut i = 0;
        #[cfg(not(feature = "simd"))]
        let i = 0;

        #[cfg(feature = "simd")]
        {
            let raw = buf.as_raw_mut();
            while i + 4 <= frames {
                let mut p_arr = [base_pan; 4];
                if let Some(b) = pan_mod {
                    for (k, p_val) in p_arr.iter_mut().enumerate() {
                        *p_val += b.get(i + k).copied().unwrap_or(0.0);
                    }
                } else if let Some(slice) = pan_slice {
                    for (k, p_val) in p_arr.iter_mut().enumerate() {
                        *p_val = slice.get(i + k).copied().unwrap_or(*p_val);
                    }
                }

                let mut g_arr = [0.0; 8];
                for k in 0..4 {
                    let (gain_l, gain_r) = Self::compute_pan_gains(p_arr[k], is_mono_upmix);
                    g_arr[k * 2] = gain_l;
                    g_arr[k * 2 + 1] = gain_r;
                }

                let g_vec = f32x8::from(g_arr);
                let mut b_arr = [0.0; 8];
                b_arr.copy_from_slice(&raw[i * 2..i * 2 + 8]);
                let b_vec = f32x8::from(b_arr);
                let res = b_vec * g_vec;
                let res_arr: [f32; 8] = res.into();
                raw[i * 2..i * 2 + 8].copy_from_slice(&res_arr);
                i += 4;
            }
        }

        for (idx, frame) in buf.frames_iter_mut().enumerate().take(frames).skip(i) {
            let mut p = base_pan;
            if let Some(b) = pan_mod {
                p += b.get(idx).copied().unwrap_or(0.0);
            } else if let Some(slice) = pan_slice {
                p = slice.get(idx).copied().unwrap_or(p);
            }
            let (left_gain, right_gain) = Self::compute_pan_gains(p, is_mono_upmix);
            frame[0] *= left_gain;
            frame[1] *= right_gain;
        }
    }
}

/// Applies per-frame gain from a gain buffer to an audio buffer, with optional SIMD acceleration.
fn apply_gain_to_buffer(
    buffer: &mut crate::graph::AudioBuffer,
    gain_buf: &crate::graph::AudioBuffer,
    frames: usize,
) {
    #[cfg(feature = "simd")]
    let mut i = 0;
    #[cfg(not(feature = "simd"))]
    let i = 0;
    #[cfg(feature = "simd")]
    let channels = buffer.channels();
    #[cfg(feature = "simd")]
    let raw_buf = buffer.as_raw_mut();
    let gain_raw = gain_buf.as_raw();

    #[cfg(feature = "simd")]
    {
        use wide::f32x8;

        if channels == 1 {
            while i + 8 <= frames {
                let mut g_arr = [0.0; 8];
                g_arr.copy_from_slice(&gain_raw[i..i + 8]);
                let g_vec = f32x8::from(g_arr).max(f32x8::ZERO);

                let mut b_arr = [0.0; 8];
                b_arr.copy_from_slice(&raw_buf[i..i + 8]);
                let b_vec = f32x8::from(b_arr);

                let res = b_vec * g_vec;
                let res_arr: [f32; 8] = res.into();
                raw_buf[i..i + 8].copy_from_slice(&res_arr);
                i += 8;
            }
        } else if channels == 2 {
            while i + 4 <= frames {
                let mut g_vals = [0.0; 8];
                for k in 0..4 {
                    let g = gain_raw[i + k].max(0.0);
                    g_vals[k * 2] = g;
                    g_vals[k * 2 + 1] = g;
                }
                let g_vec = f32x8::from(g_vals);

                let mut b_vals = [0.0; 8];
                b_vals.copy_from_slice(&raw_buf[i * 2..i * 2 + 8]);
                let b_vec = f32x8::from(b_vals);

                let res = b_vec * g_vec;
                let res_arr: [f32; 8] = res.into();
                raw_buf[i * 2..i * 2 + 8].copy_from_slice(&res_arr);
                i += 4;
            }
        }
    }

    for (idx, frame) in buffer.frames_iter_mut().enumerate().take(frames).skip(i) {
        let final_gain = gain_raw[idx].max(0.0);
        for sample in frame.iter_mut() {
            *sample *= final_gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::sync::Arc;

    use super::*;

    #[test]
    fn test_amplifier_default_values() {
        let node = AmplifierNode::default();
        assert!(
            (node.gain - 1.0).abs() < f32::EPSILON,
            "Default gain should be 1.0"
        );
        assert!(node.pan.abs() < f32::EPSILON, "Default pan should be 0.0");
        assert!(!node.initialized, "Should not be initialized by default");
        assert!(node.pan_idx.is_none());
        assert!(node.gain_idx.is_none());
    }

    #[test]
    fn test_amplifier_gain_smoother_initial_value() {
        let node = AmplifierNode::default();
        assert!(
            (node.gain_smoother.current_value - 1.0).abs() < f32::EPSILON,
            "Gain smoother should start at 1.0"
        );
    }

    #[test]
    fn test_amplifier_handle_message_updates_state() {
        let mut node = AmplifierNode::default();
        let state = AmplifierState {
            gain: 0.5,
            pan: -0.3,
        };
        let msg = crate::graph::GraphMessage::Custom(Arc::new(state));
        node.handle_message_impl(msg);
        assert!((node.gain - 0.5).abs() < f32::EPSILON);
        assert!((node.pan - (-0.3)).abs() < f32::EPSILON);
    }

    #[test]
    fn test_amplifier_poll_status_returns_none() {
        let mut node = AmplifierNode::default();
        assert!(node.poll_status_impl().is_none());
    }

    #[test]
    fn test_amplifier_active_voices_is_zero() {
        let node = AmplifierNode::default();
        assert_eq!(node.active_voices_impl(), 0);
    }

    #[test]
    fn test_constant_power_panning_center() {
        // At pan=0 (center), both L and R gains should be equal
        let pan = 0.0_f32;
        let angle = (pan + 1.0) * core::f32::consts::FRAC_PI_4;
        let left_gain = crate::fast_math::fast_cos(angle);
        let right_gain = crate::fast_math::fast_sin(angle);
        assert!(
            (left_gain - right_gain).abs() < 0.01,
            "At center pan, L ({left_gain}) and R ({right_gain}) gains should be equal"
        );
    }

    #[test]
    fn test_constant_power_panning_full_left() {
        // At pan=-1 (full left), left gain should be ~1.0, right ~0.0
        let pan = -1.0_f32;
        let angle = (pan + 1.0) * core::f32::consts::FRAC_PI_4;
        let left_gain = crate::fast_math::fast_cos(angle);
        let right_gain = crate::fast_math::fast_sin(angle);
        assert!(
            (left_gain - 1.0).abs() < 0.01,
            "Full left pan: left gain should be ~1.0, got {left_gain}"
        );
        assert!(
            right_gain.abs() < 0.01,
            "Full left pan: right gain should be ~0.0, got {right_gain}"
        );
    }

    #[test]
    fn test_constant_power_panning_full_right() {
        // At pan=1 (full right), right gain should be ~1.0, left ~0.0
        let pan = 1.0_f32;
        let angle = (pan + 1.0) * core::f32::consts::FRAC_PI_4;
        let left_gain = crate::fast_math::fast_cos(angle);
        let right_gain = crate::fast_math::fast_sin(angle);
        assert!(
            left_gain.abs() < 0.01,
            "Full right pan: left gain should be ~0.0, got {left_gain}"
        );
        assert!(
            (right_gain - 1.0).abs() < 0.01,
            "Full right pan: right gain should be ~1.0, got {right_gain}"
        );
    }

    #[test]
    fn test_constant_power_panning_energy_preservation() {
        // Constant power panning should preserve total energy: L^2 + R^2 ≈ 1
        for pan_val in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            let angle = (pan_val + 1.0) * core::f32::consts::FRAC_PI_4;
            let left_gain = crate::fast_math::fast_cos(angle);
            let right_gain = crate::fast_math::fast_sin(angle);
            let total_energy = left_gain * left_gain + right_gain * right_gain;
            assert!(
                (total_energy - 1.0).abs() < 0.05,
                "Constant power panning at pan={pan_val}: L²+R² = {total_energy}, should be ~1.0"
            );
        }
    }

    #[test]
    fn test_amplifier_get_midi_output_returns_none() {
        let mut node = AmplifierNode::default();
        assert!(node.get_midi_output_impl().is_none());
    }

    #[test]
    fn test_amplifier_reset_clears_smoother_and_restores_fresh_output() {
        use crate::graph::{DataBatch, GraphNode};

        const FRAMES: usize = 32;
        const CHANNELS: usize = 1;
        const DIRTY_GAIN: f32 = 0.2;
        const TARGET_GAIN: f32 = 0.85;
        const TARGET_PAN: f32 = -0.35;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: CHANNELS,
            ..ProcessContext::default()
        };

        let mut node = AmplifierNode::default();
        let mut dirty_in = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        dirty_in.as_raw_mut().fill(1.0);
        let dirty_out = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(dirty_in),
                DataValue::Control(DIRTY_GAIN),
                DataValue::Control(TARGET_PAN),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        assert_ne!(dirty_out.len(), 0);
        assert!(node.initialized);

        node.gain = TARGET_GAIN;
        node.pan = TARGET_PAN;
        node.reset();

        assert!(!node.initialized);
        assert!((node.gain - TARGET_GAIN).abs() < f32::EPSILON);
        assert!((node.pan - TARGET_PAN).abs() < f32::EPSILON);
        assert!((node.gain_smoother.current_value - TARGET_GAIN).abs() < f32::EPSILON);

        let mut fresh = AmplifierNode::default();
        fresh.gain = TARGET_GAIN;
        fresh.pan = TARGET_PAN;

        let mut in_reset = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_reset.as_raw_mut().fill(1.0);
        let mut in_fresh = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_fresh.as_raw_mut().fill(1.0);

        let out_reset = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(in_reset),
                DataValue::Control(TARGET_GAIN),
                DataValue::Control(TARGET_PAN),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let out_fresh = fresh.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(in_fresh),
                DataValue::Control(TARGET_GAIN),
                DataValue::Control(TARGET_PAN),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );

        let Some(DataValue::Audio(buf_reset)) = out_reset.get(0) else {
            panic!("Expected audio output after reset");
        };
        let Some(DataValue::Audio(buf_fresh)) = out_fresh.get(0) else {
            panic!("Expected audio output from fresh node");
        };
        for (&a, &b) in buf_reset.as_raw().iter().zip(buf_fresh.as_raw().iter()) {
            assert!((a - b).abs() < 1e-6, "Mismatch after reset: {a} vs {b}");
        }
    }
}
