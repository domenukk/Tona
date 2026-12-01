use core::f32::consts::PI;

use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    constants::DEFAULT_SAMPLE_RATE,
    fast_math::{FastMathExt, db_to_linear, ext::MissingFloatExt, fast_exp},
    graph::ProcessContext,
};

pub const MAX_CHANNELS: usize = 2;

/// 2nd-order Direct Form II Transposed Biquad Section.
#[derive(Debug, Clone, Copy, Default)]
pub struct BiquadSection {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
    pub s1: f32,
    pub s2: f32,
}

impl BiquadSection {
    #[inline(always)]
    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.b0.fast_mul_add(x, self.s1);
        self.s1 = crate::dsp::zdf_ladder::flush_denormal(
            self.b1.fast_mul_add(x, (-self.a1).fast_mul_add(y, self.s2)),
        );
        self.s2 = crate::dsp::zdf_ladder::flush_denormal(self.b2.fast_mul_add(x, -self.a2 * y));
        y
    }

    #[inline]
    pub const fn reset(&mut self) {
        self.s1 = 0.0;
        self.s2 = 0.0;
    }

    /// Configures 2nd-order Butterworth Low-Pass (Q = 0.7071).
    pub fn set_lowpass(&mut self, fc: f32, sr: f32) {
        let w0 = (PI * fc / sr).clamp(0.0001, PI * 0.499);
        let k = MissingFloatExt::tan(w0);
        let k2 = k * k;
        let sqrt2_k = core::f32::consts::SQRT_2 * k;
        let norm = 1.0 / (1.0 + sqrt2_k + k2);

        self.b0 = k2 * norm;
        self.b1 = 2.0 * self.b0;
        self.b2 = self.b0;
        self.a1 = 2.0 * (k2 - 1.0) * norm;
        self.a2 = (1.0 - sqrt2_k + k2) * norm;
    }

    /// Configures 2nd-order Butterworth High-Pass (Q = 0.7071).
    pub fn set_highpass(&mut self, fc: f32, sr: f32) {
        let w0 = (PI * fc / sr).clamp(0.0001, PI * 0.499);
        let k = libm::tanf(w0);
        let k2 = k * k;
        let sqrt2_k = core::f32::consts::SQRT_2 * k;
        let norm = 1.0 / (1.0 + sqrt2_k + k2);

        self.b0 = norm;
        self.b1 = -2.0 * norm;
        self.b2 = norm;
        self.a1 = 2.0 * (k2 - 1.0) * norm;
        self.a2 = (1.0 - sqrt2_k + k2) * norm;
    }

    /// Configures 2nd-order Butterworth All-Pass (Q = 0.7071).
    pub fn set_allpass(&mut self, fc: f32, sr: f32) {
        let w0 = (PI * fc / sr).clamp(0.0001, PI * 0.499);
        let k = libm::tanf(w0);
        let k2 = k * k;
        let sqrt2_k = core::f32::consts::SQRT_2 * k;
        let norm = 1.0 / (1.0 + sqrt2_k + k2);

        self.b0 = (1.0 - sqrt2_k + k2) * norm;
        self.b1 = 2.0 * (k2 - 1.0) * norm;
        self.b2 = 1.0;
        self.a1 = self.b1;
        self.a2 = self.b0;
    }
}

/// 4th-order Linkwitz-Riley (24 dB/oct) crossover branch (two cascaded Butterworth biquads).
#[derive(Debug, Clone, Copy, Default)]
pub struct Lr4Branch {
    pub stage1: BiquadSection,
    pub stage2: BiquadSection,
}

impl Lr4Branch {
    #[inline(always)]
    pub fn process(&mut self, x: f32) -> f32 {
        self.stage2.process(self.stage1.process(x))
    }

    #[inline]
    pub const fn reset(&mut self) {
        self.stage1.reset();
        self.stage2.reset();
    }
}

/// 3-band LR4 Linkwitz-Riley Crossover Splitter with perfect phase matching.
#[derive(Debug, Clone, Copy, Default)]
pub struct TriBandCrossover {
    pub lp1: Lr4Branch,
    pub hp1: Lr4Branch,
    pub ap2: Lr4Branch,
    pub lp2: Lr4Branch,
    pub hp2: Lr4Branch,
}

impl TriBandCrossover {
    #[inline]
    pub fn update(&mut self, fc_low: f32, fc_high: f32, sr: f32) {
        self.lp1.stage1.set_lowpass(fc_low, sr);
        self.lp1.stage2.set_lowpass(fc_low, sr);

        self.hp1.stage1.set_highpass(fc_low, sr);
        self.hp1.stage2.set_highpass(fc_low, sr);

        self.ap2.stage1.set_allpass(fc_high, sr);
        self.ap2.stage2.set_allpass(fc_high, sr);

        self.lp2.stage1.set_lowpass(fc_high, sr);
        self.lp2.stage2.set_lowpass(fc_high, sr);

        self.hp2.stage1.set_highpass(fc_high, sr);
        self.hp2.stage2.set_highpass(fc_high, sr);
    }

    #[inline]
    pub const fn reset(&mut self) {
        self.lp1.reset();
        self.hp1.reset();
        self.ap2.reset();
        self.lp2.reset();
        self.hp2.reset();
    }

    /// Splits input sample into `(low, mid, high)` bands with flat phase-aligned sum.
    #[inline(always)]
    pub fn split(&mut self, x: f32) -> (f32, f32, f32) {
        let low_raw = self.lp1.process(x);
        let low = self.ap2.process(low_raw);

        let high_mid = self.hp1.process(x);
        let mid = self.lp2.process(high_mid);
        let high = self.hp2.process(high_mid);

        (low, mid, high)
    }
}

/// Per-band differential envelope transient extractor.
#[derive(Debug, Clone, Copy, Default)]
pub struct BandTransientShaper {
    pub fast_env: f32,
    pub slow_env: f32,
}

/// Envelope follower ballistics time constants for multiband transient shaping.
#[derive(Debug, Clone, Copy, Default)]
pub struct TransientBallistics {
    pub fast_att: f32,
    pub fast_rel: f32,
    pub slow_att: f32,
    pub slow_rel: f32,
}

impl BandTransientShaper {
    #[inline]
    pub const fn reset(&mut self) {
        self.fast_env = 0.0;
        self.slow_env = 0.0;
    }

    #[inline(always)]
    pub fn process(
        &mut self,
        x: f32,
        attack_db: f32,
        sustain_db: f32,
        b: &TransientBallistics,
    ) -> f32 {
        let det_in = x.abs();

        let fast_coeff = if det_in > self.fast_env {
            b.fast_att
        } else {
            b.fast_rel
        };
        self.fast_env = fast_coeff * self.fast_env + (1.0 - fast_coeff) * det_in;
        self.fast_env = crate::dsp::zdf_ladder::flush_denormal(self.fast_env);

        let slow_coeff = if det_in > self.slow_env {
            b.slow_att
        } else {
            b.slow_rel
        };
        self.slow_env = slow_coeff * self.slow_env + (1.0 - slow_coeff) * det_in;
        self.slow_env = crate::dsp::zdf_ladder::flush_denormal(self.slow_env);

        let fast_db = if self.fast_env > 1e-6 {
            20.0 * self.fast_env.fast_log10()
        } else {
            -120.0
        };
        let slow_db = if self.slow_env > 1e-6 {
            20.0 * self.slow_env.fast_log10()
        } else {
            -120.0
        };

        let diff_db = fast_db - slow_db;
        let attack_amount = (diff_db / 6.0).clamp(0.0, 1.0);
        let sustain_amount = (-diff_db / 6.0).clamp(0.0, 1.0);

        let apply_db = attack_db * attack_amount + sustain_db * sustain_amount;
        let gain = db_to_linear(apply_db.clamp(-36.0, 36.0));

        x * gain
    }
}

/// 3-Band Linkwitz-Riley Multiband Transient Designer Node.
/// Provides independent attack punch and sustain tail shaping across Low, Mid, and High frequency bands.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "MultibandTransient",
    doc = "docs/modules/multiband_transient.md",
    effect
)]
#[inputs(
    r#in(Audio, required, doc = "Audio input"),
    low_attack(
        Audio,
        Control,
        default = 0.0,
        min = -24.0,
        max = 24.0,
        doc = "Low band attack punch gain in dB (-24.0 to +24.0 dB)"
    ),
    low_sustain(
        Audio,
        Control,
        default = 0.0,
        min = -24.0,
        max = 24.0,
        doc = "Low band sustain body gain in dB (-24.0 to +24.0 dB)"
    ),
    mid_attack(
        Audio,
        Control,
        default = 0.0,
        min = -24.0,
        max = 24.0,
        doc = "Mid band attack punch gain in dB (-24.0 to +24.0 dB)"
    ),
    mid_sustain(
        Audio,
        Control,
        default = 0.0,
        min = -24.0,
        max = 24.0,
        doc = "Mid band sustain body gain in dB (-24.0 to +24.0 dB)"
    ),
    high_attack(
        Audio,
        Control,
        default = 0.0,
        min = -24.0,
        max = 24.0,
        doc = "High band attack punch gain in dB (-24.0 to +24.0 dB)"
    ),
    high_sustain(
        Audio,
        Control,
        default = 0.0,
        min = -24.0,
        max = 24.0,
        doc = "High band sustain body gain in dB (-24.0 to +24.0 dB)"
    ),
    crossover_low(
        Control,
        default = 200.0,
        min = 40.0,
        max = 1000.0,
        doc = "Low/Mid crossover frequency in Hz (default 200 Hz, range 40..1000 Hz)"
    ),
    crossover_high(
        Control,
        default = 3000.0,
        min = 1000.0,
        max = 12000.0,
        doc = "Mid/High crossover frequency in Hz (default 3000 Hz, range 1000..12000 Hz)"
    ),
    mix(
        Audio,
        Control,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "Dry / Wet mix balance (0.0 to 1.0)"
    ),
    gain(
        Audio,
        Control,
        default = 1.0,
        min = 0.0,
        max = 4.0,
        doc = "Master output linear gain factor"
    )
)]
#[outputs(out(
    Audio,
    required,
    doc = "Multiband transient shaped stereo audio output"
))]
pub struct MultibandTransientNode {
    pub crossovers: [TriBandCrossover; MAX_CHANNELS],
    pub low_shapers: [BandTransientShaper; MAX_CHANNELS],
    pub mid_shapers: [BandTransientShaper; MAX_CHANNELS],
    pub high_shapers: [BandTransientShaper; MAX_CHANNELS],
    pub last_fc_low: f32,
    pub last_fc_high: f32,
    pub sample_rate: f32,
    pub smoothed_low_att: f32,
    pub smoothed_low_sus: f32,
    pub smoothed_mid_att: f32,
    pub smoothed_mid_sus: f32,
    pub smoothed_high_att: f32,
    pub smoothed_high_sus: f32,
    pub smoothed_mix: f32,
    pub smoothed_gain: f32,
    pub smoother_initialized: bool,
}

impl Default for MultibandTransientNode {
    fn default() -> Self {
        Self {
            low_attack: 0.0,
            low_sustain: 0.0,
            mid_attack: 0.0,
            mid_sustain: 0.0,
            high_attack: 0.0,
            high_sustain: 0.0,
            crossover_low: 200.0,
            crossover_high: 3000.0,
            mix: 1.0,
            gain: 1.0,
            crossovers: [TriBandCrossover::default(); MAX_CHANNELS],
            low_shapers: [BandTransientShaper::default(); MAX_CHANNELS],
            mid_shapers: [BandTransientShaper::default(); MAX_CHANNELS],
            high_shapers: [BandTransientShaper::default(); MAX_CHANNELS],
            last_fc_low: 0.0,
            last_fc_high: 0.0,
            sample_rate: DEFAULT_SAMPLE_RATE,
            smoothed_low_att: 0.0,
            smoothed_low_sus: 0.0,
            smoothed_mid_att: 0.0,
            smoothed_mid_sus: 0.0,
            smoothed_high_att: 0.0,
            smoothed_high_sus: 0.0,
            smoothed_mix: 1.0,
            smoothed_gain: 1.0,
            smoother_initialized: false,
        }
    }
}

impl MultibandTransientNode {
    pub fn reset_impl(&mut self) {
        for ch in 0..MAX_CHANNELS {
            self.crossovers[ch].reset();
            self.low_shapers[ch].reset();
            self.mid_shapers[ch].reset();
            self.high_shapers[ch].reset();
        }
        self.last_fc_low = 0.0;
        self.last_fc_high = 0.0;
        self.smoother_initialized = false;
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.reset_impl();
    }

    pub(crate) fn process(
        &mut self,
        inputs: MultibandTransientNodeInputs,
        outputs: &mut MultibandTransientNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let in_buf = inputs.r#in;
        let channels = in_buf
            .as_ref()
            .map_or(context.channels, |b| b.channels())
            .clamp(1, MAX_CHANNELS);
        if context.sample_rate > 0.0 && (self.sample_rate - context.sample_rate as f32).abs() > 0.1
        {
            self.sample_rate = context.sample_rate as f32;
            self.last_fc_low = 0.0;
            self.last_fc_high = 0.0;
        }
        let sr = self.sample_rate.max(1000.0);

        let target_low_att = inputs.low_attack.base().clamp(-24.0, 24.0);
        let target_low_sus = inputs.low_sustain.base().clamp(-24.0, 24.0);
        let target_mid_att = inputs.mid_attack.base().clamp(-24.0, 24.0);
        let target_mid_sus = inputs.mid_sustain.base().clamp(-24.0, 24.0);
        let target_high_att = inputs.high_attack.base().clamp(-24.0, 24.0);
        let target_high_sus = inputs.high_sustain.base().clamp(-24.0, 24.0);

        let fc_low = inputs.crossover_low.base().clamp(40.0, 1000.0);
        let fc_high = inputs.crossover_high.base().clamp(1000.0, 12000.0);
        let target_mix = inputs.mix.base().clamp(0.0, 1.0);
        let target_gain = inputs.gain.base().clamp(0.0, 16.0);
        if !self.smoother_initialized {
            self.smoothed_low_att = target_low_att;
            self.smoothed_low_sus = target_low_sus;
            self.smoothed_mid_att = target_mid_att;
            self.smoothed_mid_sus = target_mid_sus;
            self.smoothed_high_att = target_high_att;
            self.smoothed_high_sus = target_high_sus;
            self.smoothed_mix = target_mix;
            self.smoothed_gain = target_gain;
            self.smoother_initialized = true;
        }
        let smooth_alpha = 0.025_f32;

        if (fc_low - self.last_fc_low).abs() > 0.1 || (fc_high - self.last_fc_high).abs() > 0.1 {
            for crossover in self.crossovers.iter_mut().take(MAX_CHANNELS) {
                crossover.update(fc_low, fc_high, sr);
            }
            self.last_fc_low = fc_low;
            self.last_fc_high = fc_high;
        }

        // Time constants for envelope follower
        let fast_att_coeff = fast_exp(-1.0 / (0.0015 * sr));
        let fast_rel_coeff = fast_exp(-1.0 / (0.020 * sr));
        let slow_att_coeff = fast_exp(-1.0 / (0.015 * sr));
        let slow_rel_coeff = fast_exp(-1.0 / (0.120 * sr));
        let ballistics = TransientBallistics {
            fast_att: fast_att_coeff,
            fast_rel: fast_rel_coeff,
            slow_att: slow_att_coeff,
            slow_rel: slow_rel_coeff,
        };

        let mut out_buffer = pool.get_audio_buffer_zeroed(frames, channels);
        let raw_out = out_buffer.as_raw_mut();

        if let Some(mut in_audio) = in_buf {
            in_audio.bake_gain();
            let raw_in = in_audio.as_raw();
            let in_chans = in_audio.channels();

            for i in 0..frames {
                self.smoothed_low_att += smooth_alpha * (target_low_att - self.smoothed_low_att);
                self.smoothed_low_sus += smooth_alpha * (target_low_sus - self.smoothed_low_sus);
                self.smoothed_mid_att += smooth_alpha * (target_mid_att - self.smoothed_mid_att);
                self.smoothed_mid_sus += smooth_alpha * (target_mid_sus - self.smoothed_mid_sus);
                self.smoothed_high_att += smooth_alpha * (target_high_att - self.smoothed_high_att);
                self.smoothed_high_sus += smooth_alpha * (target_high_sus - self.smoothed_high_sus);
                self.smoothed_mix += smooth_alpha * (target_mix - self.smoothed_mix);
                self.smoothed_gain += smooth_alpha * (target_gain - self.smoothed_gain);
                let low_att = self.smoothed_low_att;
                let low_sus = self.smoothed_low_sus;
                let mid_att = self.smoothed_mid_att;
                let mid_sus = self.smoothed_mid_sus;
                let high_att = self.smoothed_high_att;
                let high_sus = self.smoothed_high_sus;
                let mix_val = self.smoothed_mix;
                let gain_val = self.smoothed_gain;
                for ch in 0..channels {
                    let in_ch = ch.min(in_chans.saturating_sub(1));
                    let crossover = &mut self.crossovers[ch];
                    let low_shaper = &mut self.low_shapers[ch];
                    let mid_shaper = &mut self.mid_shapers[ch];
                    let high_shaper = &mut self.high_shapers[ch];

                    let dry = raw_in[i * in_chans + in_ch];
                    let (low_in, mid_in, high_in) = crossover.split(dry);

                    let low_out = low_shaper.process(low_in, low_att, low_sus, &ballistics);
                    let mid_out = mid_shaper.process(mid_in, mid_att, mid_sus, &ballistics);
                    let high_out = high_shaper.process(high_in, high_att, high_sus, &ballistics);

                    let wet = (low_out + mid_out + high_out) * gain_val;
                    raw_out[i * channels + ch] = dry + mix_val * (wet - dry);
                }
            }
            pool.return_audio_buffer(in_audio);
        }

        outputs.set_out(out_buffer, pool);
    }
}

#[cfg(test)]
pub mod tests {
    use alloc::{vec, vec::Vec};
    use core::f32::consts::PI;

    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    #[test]
    fn test_multiband_transient_isolated_low_punch_without_high_hat_harshness() {
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(48000.0, 2, 0);
        let sr = 48000.0f32;

        let mut node = MultibandTransientNode {
            sample_rate: sr,
            ..Default::default()
        };

        let block_size = 256;
        let num_blocks = 16;
        let total_samples = block_size * num_blocks;

        // Generate input signal:
        // 1. Kick transient at 60 Hz: starts at sample 512, decaying pulse
        // 2. High-hat tone at 10 kHz: steady continuous 0.1 amplitude
        let mut in_samples = vec![0.0f32; total_samples];
        for (i, s) in in_samples.iter_mut().enumerate().take(total_samples) {
            let t = i as f32 / sr;
            let hi_hat = (2.0 * PI * 10000.0 * t).sin() * 0.1;
            let kick = if (512..1536).contains(&i) {
                let kick_t = (i - 512) as f32 / sr;
                let kick_env = (-kick_t * 25.0).exp();
                (2.0 * PI * 60.0 * kick_t).sin() * kick_env * 0.8
            } else {
                0.0
            };
            *s = kick + hi_hat;
        }

        // Run baseline (0 dB attack)
        let mut baseline_out = Vec::new();
        for block_idx in 0..num_blocks {
            let mut in_buf = pool.get_audio_buffer(block_size, 2);
            let raw = in_buf.as_raw_mut();
            for i in 0..block_size {
                let sample = in_samples[block_idx * block_size + i];
                raw[i * 2] = sample;
                raw[i * 2 + 1] = sample;
            }
            let inputs = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.0),    // low_attack
                DataValue::Control(0.0),    // low_sustain
                DataValue::Control(0.0),    // mid_attack
                DataValue::Control(0.0),    // mid_sustain
                DataValue::Control(0.0),    // high_attack
                DataValue::Control(0.0),    // high_sustain
                DataValue::Control(200.0),  // crossover_low
                DataValue::Control(3000.0), // crossover_high
                DataValue::Control(1.0),    // mix
                DataValue::Control(1.0),    // gain
            ]);
            let outputs = node.process_buffer(inputs, block_size, &mut pool, &context);
            let DataValue::Audio(out_buf) = &outputs[0] else {
                panic!("expected audio")
            };
            baseline_out.extend_from_slice(out_buf.as_raw());
        }

        // Run with +6 dB low attack boost
        node.reset_impl();
        let mut boosted_out = Vec::new();
        for block_idx in 0..num_blocks {
            let mut in_buf = pool.get_audio_buffer(block_size, 2);
            let raw = in_buf.as_raw_mut();
            for i in 0..block_size {
                let sample = in_samples[block_idx * block_size + i];
                raw[i * 2] = sample;
                raw[i * 2 + 1] = sample;
            }
            let inputs = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(6.0),    // low_attack = +6 dB boost!
                DataValue::Control(0.0),    // low_sustain
                DataValue::Control(0.0),    // mid_attack
                DataValue::Control(0.0),    // mid_sustain
                DataValue::Control(0.0),    // high_attack = 0 dB
                DataValue::Control(0.0),    // high_sustain
                DataValue::Control(200.0),  // crossover_low
                DataValue::Control(3000.0), // crossover_high
                DataValue::Control(1.0),    // mix
                DataValue::Control(1.0),    // gain
            ]);
            let outputs = node.process_buffer(inputs, block_size, &mut pool, &context);
            let DataValue::Audio(out_buf) = &outputs[0] else {
                panic!("expected audio")
            };
            boosted_out.extend_from_slice(out_buf.as_raw());
        }

        // Measure peak 60 Hz kick transient (samples 512..1024 -> stereo floats 1024..2048)
        let base_kick_peak = baseline_out[1024..2048]
            .iter()
            .fold(0.0f32, |m, &s| m.max(s.abs()));
        let boost_kick_peak = boosted_out[1024..2048]
            .iter()
            .fold(0.0f32, |m, &s| m.max(s.abs()));
        let kick_gain_db = 20.0 * (boost_kick_peak / base_kick_peak).log10();

        // Measure steady 10 kHz hi-hat amplitude (samples 2048..3072 -> stereo floats 4096..6144)
        let base_hihat_peak = baseline_out[4096..6144]
            .iter()
            .fold(0.0f32, |m, &s| m.max(s.abs()));
        let boost_hihat_peak = boosted_out[4096..6144]
            .iter()
            .fold(0.0f32, |m, &s| m.max(s.abs()));
        let hihat_delta_db = (20.0 * (boost_hihat_peak / base_hihat_peak).log10()).abs();

        assert!(
            kick_gain_db >= 4.0,
            "Low band transient punch must increase by >= 4.0 dB, got {kick_gain_db:.2} dB"
        );
        assert!(
            hihat_delta_db < 0.3,
            "10 kHz hi-hat peak must remain unaffected (< 0.3 dB change), got {hihat_delta_db:.2} dB delta"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
