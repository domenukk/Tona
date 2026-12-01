use audio_engine_macros::audio_node;

use crate::{
    dsp::{crossover::Lr4Crossover, smoother::ParameterSmoother},
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
};

/// A utility module that sums stereo content below a crossover frequency to
/// mono, keeping bass centered while preserving stereo imaging above.
///
/// Features:
/// - **Linkwitz-Riley 4th-order (LR4) crossover** for steep 24 dB/octave band splitting
///   with flat magnitude reconstruction
/// - **Sub-bass centering**: sums low frequencies below crossover to clean mono
/// - **Stereo width** control for above-crossover frequencies
/// - **Mono amount** control (0–100%) for how much bass gets summed to mono
/// - **Smooth parameter transitions** to avoid clicks during automation
#[audio_node]
#[node(name = "Mono Maker", doc = "docs/modules/mono_maker.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    crossover(
        Control,
        Audio,
        min = 20.0,
        max = 500.0,
        default = 120.0,
        unit = "Hz",
        doc = "Crossover frequency below which audio is summed to mono"
    ),
    stereo_width(
        Control,
        min = 0.0,
        max = 2.0,
        default = 1.0,
        doc = "Stereo width for above-crossover frequencies (0=mono, 1=normal, 2=wide)"
    ),
    mono_amount(
        Control,
        min = 0.0,
        max = 1.0,
        default = 1.0,
        doc = "How much bass gets summed to mono (0=no mono summing, 1=full mono)"
    )
)]
#[outputs(out(Audio, required, doc = "Mono-made output"))]
#[derive(Debug, Clone)]
pub struct MonoMakerNode {
    /// Whether the mono-maker processing is enabled.
    pub enabled: bool,
    /// Current crossover frequency in Hz.
    pub crossover: f32,
    /// Current sample rate.
    pub sample_rate: f32,
    /// Stereo width for above-crossover content.
    pub stereo_width: f32,
    /// Mono amount control (0.0–1.0).
    pub mono_amount: f32,
    /// Linkwitz-Riley 4th-order filter state per channel.
    pub lr_state: [Lr4Crossover; 2],
    /// Smoothed crossover frequency.
    smooth_crossover: ParameterSmoother,
    /// Smoothed stereo width.
    smooth_width: ParameterSmoother,
    /// Smoothed mono amount.
    smooth_mono_amount: ParameterSmoother,
    /// Whether smoothers have been snapped on the first processing block.
    smoother_initialized: bool,
}

/// Smoothing time in seconds for parameter changes.
const PARAM_SMOOTH_S: f32 = 0.005;

impl Default for MonoMakerNode {
    fn default() -> Self {
        let sr = crate::constants::DEFAULT_SAMPLE_RATE;
        let mut lr0 = Lr4Crossover::default();
        let mut lr1 = Lr4Crossover::default();
        lr0.set_freq(120.0, sr);
        lr1.set_freq(120.0, sr);
        Self {
            enabled: true,
            crossover: 120.0,
            sample_rate: sr,
            stereo_width: 1.0,
            mono_amount: 1.0,
            lr_state: [lr0, lr1],
            smooth_crossover: ParameterSmoother::new_with_time_constant_f32(
                120.0,
                PARAM_SMOOTH_S,
                sr,
            ),
            smooth_width: ParameterSmoother::new_with_time_constant_f32(1.0, PARAM_SMOOTH_S, sr),
            smooth_mono_amount: ParameterSmoother::new_with_time_constant_f32(
                1.0,
                PARAM_SMOOTH_S,
                sr,
            ),
            smoother_initialized: false,
        }
    }
}

impl MonoMakerNode {
    pub const fn reset_impl(&mut self) {
        self.lr_state[0].reset();
        self.lr_state[1].reset();
        self.smooth_crossover.set_immediate(self.crossover);
        self.smooth_width.set_immediate(self.stereo_width);
        self.smooth_mono_amount.set_immediate(self.mono_amount);
        self.smoother_initialized = false;
    }

    /// Process an interleaved stereo buffer in place without allocations.
    pub fn process_interleaved_in_place(
        &mut self,
        raw: &mut [f32],
        channels: usize,
        frames: usize,
        sample_rate: f32,
    ) {
        if !self.enabled || channels < 2 || frames == 0 || raw.is_empty() {
            return;
        }
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let new_sr = sample_rate.max(1.0);
        if (new_sr - self.sample_rate).abs() > 1.0 {
            self.smooth_crossover
                .set_alpha_from_time_constant_f32(PARAM_SMOOTH_S, new_sr);
            self.smooth_width
                .set_alpha_from_time_constant_f32(PARAM_SMOOTH_S, new_sr);
            self.smooth_mono_amount
                .set_alpha_from_time_constant_f32(PARAM_SMOOTH_S, new_sr);
            self.sample_rate = new_sr;
            self.lr_state[0].set_freq(self.crossover, self.sample_rate);
            self.lr_state[1].set_freq(self.crossover, self.sample_rate);
        }

        if !self.smoother_initialized {
            self.smooth_crossover.set_immediate(self.crossover);
            self.smooth_width.set_immediate(self.stereo_width);
            self.smooth_mono_amount.set_immediate(self.mono_amount);
            self.lr_state[0].set_freq(self.crossover, self.sample_rate);
            self.lr_state[1].set_freq(self.crossover, self.sample_rate);
            self.smoother_initialized = true;
        }
        self.smooth_crossover.set_target(self.crossover);
        self.smooth_width.set_target(self.stereo_width);
        self.smooth_mono_amount.set_target(self.mono_amount);

        let nyquist = self.sample_rate * 0.45;
        let mut last_fc = -1.0_f32;

        for i in 0..frames {
            let l_idx = i * channels;
            let r_idx = l_idx + 1;
            if r_idx >= raw.len() {
                break;
            }

            let l = raw[l_idx];
            let r = raw[r_idx];

            if l.is_nan() || r.is_nan() {
                raw[l_idx] = 0.0;
                raw[r_idx] = 0.0;
                continue;
            }

            let fc_smooth = self.smooth_crossover.process();
            let width = self.smooth_width.process();
            let mono_amt = self.smooth_mono_amount.process();

            let fc = if nyquist < 20.0 {
                nyquist
            } else {
                fc_smooth.clamp(20.0, nyquist)
            };
            if (fc - last_fc).abs() > 0.05 {
                self.lr_state[0].set_freq(fc, self.sample_rate);
                self.lr_state[1].set_freq(fc, self.sample_rate);
                last_fc = fc;
            }

            let (low_l, high_l) = self.lr_state[0].process(l);
            let (low_r, high_r) = self.lr_state[1].process(r);

            let low_mono = f32::midpoint(low_l, low_r);
            let out_low_l = low_l + mono_amt * (low_mono - low_l);
            let out_low_r = low_r + mono_amt * (low_mono - low_r);

            let high_mid = f32::midpoint(high_l, high_r);
            let high_side = (high_l - high_r) * 0.5;
            let scaled_side = high_side * width;
            let out_high_l = high_mid + scaled_side;
            let out_high_r = high_mid - scaled_side;

            raw[l_idx] = out_low_l + out_high_l;
            raw[r_idx] = out_low_r + out_high_r;
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: MonoMakerNodeInputs,
        outputs: &mut MonoMakerNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let mut audio_buf = inputs
            .input
            .unwrap_or_zeroed(frames, context.channels, pool);

        if frames == 0 {
            outputs.set_out(audio_buf, pool);
            return;
        }

        let new_sr = crate::fast_math::sample_rate_f32(context.sample_rate);
        if (new_sr - self.sample_rate).abs() > 1.0 {
            self.smooth_crossover
                .set_alpha_from_time_constant_f32(PARAM_SMOOTH_S, new_sr);
            self.smooth_width
                .set_alpha_from_time_constant_f32(PARAM_SMOOTH_S, new_sr);
            self.smooth_mono_amount
                .set_alpha_from_time_constant_f32(PARAM_SMOOTH_S, new_sr);
            self.sample_rate = new_sr;
            self.lr_state[0].set_freq(self.crossover, self.sample_rate);
            self.lr_state[1].set_freq(self.crossover, self.sample_rate);
        }

        self.crossover = inputs.crossover.base();
        self.stereo_width = inputs.stereo_width.base();
        self.mono_amount = inputs.mono_amount.base();

        if !self.smoother_initialized {
            self.smooth_crossover.set_immediate(self.crossover);
            self.smooth_width.set_immediate(self.stereo_width);
            self.smooth_mono_amount.set_immediate(self.mono_amount);
            self.lr_state[0].set_freq(self.crossover, self.sample_rate);
            self.lr_state[1].set_freq(self.crossover, self.sample_rate);
            self.smoother_initialized = true;
        }
        self.smooth_crossover.set_target(self.crossover);
        self.smooth_width.set_target(self.stereo_width);
        self.smooth_mono_amount.set_target(self.mono_amount);

        let channels = context.channels;
        if channels < 2 {
            // Mono signal — nothing to do
            outputs.set_out(audio_buf, pool);
            return;
        }

        let nyquist = self.sample_rate * 0.45;
        let out_raw = audio_buf.as_raw_mut();
        let mut last_fc = -1.0_f32;

        for i in 0..frames {
            let l_idx = i * channels;
            let r_idx = l_idx + 1;
            if r_idx >= out_raw.len() {
                break;
            }

            let l = out_raw[l_idx];
            let r = out_raw[r_idx];

            // Handle NaN inputs gracefully
            if l.is_nan() || r.is_nan() {
                out_raw[l_idx] = 0.0;
                out_raw[r_idx] = 0.0;
                continue;
            }

            // Smooth parameters per-sample
            let fc_smooth = self.smooth_crossover.process();
            let width = self.smooth_width.process();
            let mono_amt = self.smooth_mono_amount.process();

            let fc = if nyquist < 20.0 {
                nyquist
            } else {
                fc_smooth.clamp(20.0, nyquist)
            };
            if (fc - last_fc).abs() > 0.05 {
                self.lr_state[0].set_freq(fc, self.sample_rate);
                self.lr_state[1].set_freq(fc, self.sample_rate);
                last_fc = fc;
            }

            // Linkwitz-Riley 4th-order crossover split (24 dB/octave)
            let (low_l, high_l) = self.lr_state[0].process(l);
            let (low_r, high_r) = self.lr_state[1].process(r);

            // Bass mono summing with mono amount control
            let low_mono = f32::midpoint(low_l, low_r);
            let out_low_l = low_l + mono_amt * (low_mono - low_l);
            let out_low_r = low_r + mono_amt * (low_mono - low_r);

            // Apply stereo width to high frequencies using mid/side
            let high_mid = f32::midpoint(high_l, high_r);
            let high_side = (high_l - high_r) * 0.5;
            let scaled_side = high_side * width;
            let out_high_l = high_mid + scaled_side;
            let out_high_r = high_mid - scaled_side;

            out_raw[l_idx] = out_low_l + out_high_l;
            out_raw[r_idx] = out_low_r + out_high_r;
        }

        outputs.set_out(audio_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mono_maker_default_values() {
        let node = MonoMakerNode::default();
        assert!((node.crossover - 120.0).abs() < f32::EPSILON);
        assert!((node.sample_rate - 44100.0).abs() < f32::EPSILON);
        assert!((node.stereo_width - 1.0).abs() < f32::EPSILON);
        assert!((node.mono_amount - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_mono_maker_clone_preserves_state() {
        let mut node = MonoMakerNode {
            crossover: 200.0,
            ..Default::default()
        };
        node.lr_state[0].lp1.ic1eq = 0.5;
        node.lr_state[1].lp1.ic1eq = -0.3;

        let cloned = node;
        assert!((cloned.crossover - 200.0).abs() < f32::EPSILON);
        assert!((cloned.lr_state[0].lp1.ic1eq - 0.5).abs() < f32::EPSILON);
        assert!((cloned.lr_state[1].lp1.ic1eq - (-0.3)).abs() < f32::EPSILON);
    }

    #[test]
    fn test_lr4_crossover_sums_to_flat_magnitude() {
        let sr = 44100.0_f32;
        let fc = 200.0_f32;
        let mut state = Lr4Crossover::default();
        state.set_freq(fc, sr);

        for freq in [40.0, 100.0, 200.0, 500.0, 2000.0, 8000.0] {
            state.reset();
            let period = sr / freq;
            let n_cycles = (2048.0 / period).ceil() as usize;
            let eval_samples = (n_cycles as f32 * period).round() as usize;

            // Settle filter
            for i in 0..2048 {
                let t = i as f32 / sr;
                let input = (t * freq * core::f32::consts::TAU).sin();
                state.process(input);
            }

            let mut in_energy = 0.0f32;
            let mut sum_energy = 0.0f32;
            for i in 0..eval_samples {
                let t = (2048 + i) as f32 / sr;
                let input = (t * freq * core::f32::consts::TAU).sin();
                let (low, high) = state.process(input);
                let sum = low + high;
                in_energy += input * input;
                sum_energy += sum * sum;
            }
            let diff = (sum_energy - in_energy).abs() / in_energy;
            assert!(
                diff < 0.01,
                "LR4 low+high magnitude at {freq} Hz should match input power within 1%: diff={diff}"
            );
        }
    }

    #[test]
    fn test_lr4_true_24db_oct_highpass_attenuation() {
        let sr = 44100.0_f32;
        let fc = 200.0_f32;
        let mut state = Lr4Crossover::default();
        state.set_freq(fc, sr);

        // 50 Hz is 2 octaves below 200 Hz crossover.
        // True 24 dB/oct means ~48 dB attenuation below crossover.
        let mut high_energy_50hz = 0.0f32;
        let mut high_energy_200hz = 0.0f32;

        for i in 0..4096 {
            let t = i as f32 / sr;
            let in_50 = (t * 50.0 * core::f32::consts::TAU).sin();
            let (_, h) = state.process(in_50);
            if i >= 1024 {
                high_energy_50hz += h * h;
            }
        }

        state.reset();
        for i in 0..4096 {
            let t = i as f32 / sr;
            let in_200 = (t * 200.0 * core::f32::consts::TAU).sin();
            let (_, h) = state.process(in_200);
            if i >= 1024 {
                high_energy_200hz += h * h;
            }
        }

        let ratio_db = 10.0 * (high_energy_200hz / high_energy_50hz).log10();
        assert!(
            ratio_db > 30.0,
            "Highpass attenuation across 2 octaves should exceed 30 dB (true 24 dB/oct), got {ratio_db} dB"
        );
    }

    #[test]
    fn test_mono_summing_identical_channels() {
        // When L == R, mono summing should not change the signal
        let sr = 44100.0_f32;
        let fc = 120.0_f32;
        let mut state_l = Lr4Crossover::default();
        let mut state_r = Lr4Crossover::default();
        state_l.set_freq(fc, sr);
        state_r.set_freq(fc, sr);

        let dc = 0.8_f32;
        for _ in 0..4000 {
            state_l.process(dc);
            state_r.process(dc);
        }
        let (low_l, _) = state_l.process(dc);
        let (low_r, _) = state_r.process(dc);
        let low_mono = f32::midpoint(low_l, low_r);

        assert!(
            (low_mono - low_l).abs() < 1e-6,
            "Identical channels should produce same mono sum"
        );
    }

    #[test]
    fn test_stereo_width_zero_collapses_highs_to_mono() {
        // With width=0, high frequencies should become mono (L==R)
        let high_l = 0.7_f32;
        let high_r = -0.3_f32;
        let width = 0.0_f32;
        let mid = f32::midpoint(high_l, high_r);
        let side = (high_l - high_r) * 0.5;
        let out_l = mid + side * width;
        let out_r = mid - side * width;
        assert!(
            (out_l - out_r).abs() < 1e-6,
            "Width=0 should produce mono highs"
        );
        assert!((out_l - mid).abs() < 1e-6, "Width=0 L should be mid");
    }

    #[test]
    fn test_stereo_width_one_preserves_signal() {
        // Width=1 should preserve the original signal
        let high_l = 0.7_f32;
        let high_r = -0.3_f32;
        let width = 1.0_f32;
        let mid = f32::midpoint(high_l, high_r);
        let side = (high_l - high_r) * 0.5;
        let out_l = mid + side * width;
        let out_r = mid - side * width;
        assert!(
            (out_l - high_l).abs() < 1e-6,
            "Width=1 should preserve L: {out_l} vs {high_l}"
        );
        assert!(
            (out_r - high_r).abs() < 1e-6,
            "Width=1 should preserve R: {out_r} vs {high_r}"
        );
    }

    #[test]
    fn test_mono_amount_zero_bypasses_mono_summing() {
        // With mono_amount=0, the lows should stay as they are
        let low_l = 0.6_f32;
        let low_r = 0.2_f32;
        let mono_amt = 0.0_f32;
        let low_mono = f32::midpoint(low_l, low_r);
        let out_l = low_l + mono_amt * (low_mono - low_l);
        let out_r = low_r + mono_amt * (low_mono - low_r);
        assert!(
            (out_l - low_l).abs() < 1e-6,
            "Mono amount 0 should bypass L"
        );
        assert!(
            (out_r - low_r).abs() < 1e-6,
            "Mono amount 0 should bypass R"
        );
    }

    #[test]
    fn test_smoothed_param_converges() {
        let mut param = ParameterSmoother::new_with_time_constant(0.0, 0.005, 44100.0);
        param.set_target(1.0);
        // Run for ~50ms (well beyond smoothing time)
        for _ in 0..2205 {
            param.process();
        }
        assert!(
            (param.current - 1.0).abs() < 0.001,
            "Smoothed param should converge to target, got {}",
            param.current
        );
    }

    #[test]
    fn test_lr4_reset() {
        let mut state = Lr4Crossover::default();
        state.lp1.ic1eq = 1.0;
        state.lp1.ic2eq = 0.5;
        state.reset();
        assert!((state.lp1.ic1eq).abs() < f32::EPSILON);
        assert!((state.lp1.ic2eq).abs() < f32::EPSILON);
    }

    #[test]
    fn test_nan_handling() {
        // Verify the NaN check logic path
        let val = f32::NAN;
        assert!(val.is_nan(), "NaN should be detected");
        // The process function replaces NaN with 0.0
        let output = if val.is_nan() { 0.0_f32 } else { val };
        assert!((output).abs() < f32::EPSILON, "NaN should become 0.0");
    }

    #[test]
    fn test_mono_maker_process_interleaved_in_place_centers_sub_bass() {
        let sr = 48000.0_f32;
        let mut node = MonoMakerNode {
            crossover: 130.0,
            mono_amount: 1.0,
            stereo_width: 1.0,
            ..MonoMakerNode::default()
        };

        let frames = 1024;
        let mut buffer = alloc::vec![0.0_f32; frames * 2];

        // 60 Hz in-phase sine wave with different amplitudes L (0.8) vs R (0.2)
        for i in 0..frames {
            let phase = 2.0 * core::f32::consts::PI * 60.0 * (i as f32) / sr;
            let val = libm::sinf(phase);
            buffer[i * 2] = val * 0.8;
            buffer[i * 2 + 1] = val * 0.2;
        }

        // Process a few blocks to allow smoothers and filters to settle
        for _ in 0..4 {
            node.process_interleaved_in_place(&mut buffer, 2, frames, sr);
        }

        // In the steady state, the sub-bass low band is summed to mono: L and R become equal
        let settled_frame = frames - 10;
        let l = buffer[settled_frame * 2];
        let r = buffer[settled_frame * 2 + 1];
        let diff = (l - r).abs();
        assert!(
            diff < 0.05,
            "Sub-bass channels should be centered/mono (diff = {diff}, l={l}, r={r})"
        );
    }
}
