use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    constants::DEFAULT_SAMPLE_RATE,
    fast_math::{FastMathExt, db_to_linear, fast_exp},
    graph::ProcessContext,
};

pub const MAX_CHANNELS: usize = 8;

pub const DEFAULT_THRESHOLD_DB: f32 = -24.0;
pub const DEFAULT_RATIO: f32 = 2.0;
pub const DEFAULT_ATTACK_SEC: f32 = 0.010;
pub const DEFAULT_RELEASE_SEC: f32 = 0.100;
pub const DEFAULT_MAX_BOOST_DB: f32 = 18.0;
pub const DEFAULT_KNEE_DB: f32 = 3.0;

/// Computes upward compression gain boost in dB for a given signal envelope in dB.
#[inline(always)]
#[must_use]
pub fn compute_upward_gain_db(
    env_db: f32,
    thresh_db: f32,
    ratio: f32,
    knee_db: f32,
    max_boost_db: f32,
) -> f32 {
    let slope = 1.0 - 1.0 / ratio.max(1.0);
    if knee_db <= 0.001 {
        if env_db < thresh_db {
            let boost = slope * (thresh_db - env_db);
            boost.clamp(0.0, max_boost_db)
        } else {
            0.0
        }
    } else {
        let half_knee = knee_db * 0.5;
        if env_db >= thresh_db + half_knee {
            0.0
        } else if env_db <= thresh_db - half_knee {
            let boost = slope * (thresh_db - env_db);
            boost.clamp(0.0, max_boost_db)
        } else {
            let delta = (thresh_db + half_knee) - env_db;
            let boost = slope * (delta * delta) / (2.0 * knee_db);
            boost.clamp(0.0, max_boost_db)
        }
    }
}

/// Upward Dynamics Compressor / Low-Level Detail Booster Node.
/// Raises low-level details, room reverberation, and subtle decays below a threshold without squashing peak transients.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "UpwardCompressor",
    doc = "docs/modules/upward_compressor.md",
    effect
)]
#[inputs(
    r#in(Audio, required, doc = "Audio input"),
    threshold(
        Audio,
        Control,
        default = -24.0,
        min = -60.0,
        max = 0.0,
        doc = "Upward compression threshold in dB (default -24 dB, range -60..0 dB)"
    ),
    ratio(
        Audio,
        Control,
        default = 2.0,
        min = 1.0,
        max = 20.0,
        doc = "Compression ratio (default 2.0, range 1.0..20.0)"
    ),
    attack(
        Audio,
        Control,
        default = 0.010,
        min = 0.0001,
        max = 1.0,
        doc = "Attack time constant in seconds (speed to drop boost on loud incoming signals, default 0.010 s)"
    ),
    release(
        Audio,
        Control,
        default = 0.100,
        min = 0.001,
        max = 2.0,
        doc = "Release time constant in seconds (speed to apply boost on quiet tails, default 0.100 s)"
    ),
    max_boost_db(
        Control,
        default = 18.0,
        min = 0.0,
        max = 36.0,
        doc = "Maximum upward gain boost ceiling in dB (default 18 dB, range 0..36 dB)"
    ),
    knee(
        Control,
        default = 3.0,
        min = 0.0,
        max = 12.0,
        doc = "Soft knee width in dB (default 3.0 dB, range 0..12 dB)"
    ),
    mix(
        Audio,
        Control,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "Dry / Wet mix balance (default 1.0, range 0.0..1.0)"
    ),
    gain(
        Audio,
        Control,
        default = 1.0,
        min = 0.0,
        max = 4.0,
        doc = "Master output linear makeup gain (default 1.0, range 0.0..4.0)"
    )
)]
#[outputs(out(Audio, required, doc = "Upward compressed audio output"))]
pub struct UpwardCompressorNode {
    pub env_states: [f32; MAX_CHANNELS],
    pub gain_states: [f32; MAX_CHANNELS],
    pub sample_rate: f32,
    pub smoothed_mix: f32,
    pub smoothed_gain: f32,
    pub smoother_initialized: bool,
}

impl Default for UpwardCompressorNode {
    fn default() -> Self {
        Self {
            threshold: DEFAULT_THRESHOLD_DB,
            ratio: DEFAULT_RATIO,
            attack: DEFAULT_ATTACK_SEC,
            release: DEFAULT_RELEASE_SEC,
            max_boost_db: DEFAULT_MAX_BOOST_DB,
            knee: DEFAULT_KNEE_DB,
            mix: 1.0,
            gain: 1.0,
            env_states: [0.0; MAX_CHANNELS],
            gain_states: [1.0; MAX_CHANNELS],
            sample_rate: DEFAULT_SAMPLE_RATE,
            smoothed_mix: 1.0,
            smoothed_gain: 1.0,
            smoother_initialized: false,
        }
    }
}

impl UpwardCompressorNode {
    pub fn reset_impl(&mut self) {
        for ch in 0..MAX_CHANNELS {
            self.env_states[ch] = 0.0;
            self.gain_states[ch] = 1.0;
        }
        self.smoother_initialized = false;
    }

    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = sr as f32;
        self.reset_impl();
    }

    pub(crate) fn process(
        &mut self,
        inputs: UpwardCompressorNodeInputs,
        outputs: &mut UpwardCompressorNodeOutputsWriter,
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
        let ctx_sr = crate::fast_math::positive_f64_to_f32(context.sample_rate);
        if ctx_sr > 0.0 && (self.sample_rate - ctx_sr).abs() > 0.1 {
            self.sample_rate = ctx_sr;
        }
        let sr = self.sample_rate.max(1000.0);

        let thresh = inputs.threshold.base().clamp(-60.0, 0.0);
        let rat = inputs.ratio.base().clamp(1.0, 20.0);
        let att_sec = inputs.attack.base().clamp(0.0001, 1.0);
        let rel_sec = inputs.release.base().clamp(0.001, 2.0);
        let max_boost = inputs.max_boost_db.base().clamp(0.0, 36.0);
        let knee_val = inputs.knee.base().clamp(0.0, 12.0);
        let target_mix = inputs.mix.base().clamp(0.0, 1.0);
        let target_gain = inputs.gain.base().clamp(0.0, 4.0);
        if !self.smoother_initialized {
            self.smoothed_mix = target_mix;
            self.smoothed_gain = target_gain;
            self.smoother_initialized = true;
        }
        let smooth_alpha = 1.0 - fast_exp(-1.0 / (0.0009 * sr));

        let att_coeff = fast_exp(-1.0 / (att_sec * sr));
        let rel_coeff = fast_exp(-1.0 / (rel_sec * sr));

        let mut out_buffer = pool.get_audio_buffer_zeroed(frames, channels);
        let raw_out = out_buffer.as_raw_mut();

        if let Some(in_audio) = in_buf {
            let raw_in = in_audio.as_raw();
            let in_chans = in_audio.channels().max(1);
            let in_gain = in_audio.gain();
            let avail_frames = in_audio.frames().min(frames);

            for i in 0..avail_frames {
                self.smoothed_mix += smooth_alpha * (target_mix - self.smoothed_mix);
                self.smoothed_gain += smooth_alpha * (target_gain - self.smoothed_gain);
                let mix_val = self.smoothed_mix;
                let gain_val = self.smoothed_gain;
                let mut linked_peak = 0.0_f32;
                for ch in 0..channels {
                    let in_ch = ch.min(in_chans - 1);
                    let dry = raw_in[i * in_chans + in_ch] * in_gain;
                    linked_peak = linked_peak.max(dry.abs());
                }
                for ch in 0..channels {
                    let in_ch = ch.min(in_chans - 1);
                    let env = &mut self.env_states[ch];
                    let smooth_gain = &mut self.gain_states[ch];

                    let dry = raw_in[i * in_chans + in_ch] * in_gain;
                    let det_in = linked_peak;

                    let coeff = if det_in > *env { att_coeff } else { rel_coeff };
                    *env = coeff * *env + (1.0 - coeff) * det_in;
                    *env = crate::dsp::zdf_ladder::flush_denormal(*env);

                    let env_db = if *env > 1e-6 {
                        20.0 * (*env).fast_log10()
                    } else {
                        -120.0
                    };

                    let target_gain_db =
                        compute_upward_gain_db(env_db, thresh, rat, knee_val, max_boost);
                    let target_linear = db_to_linear(target_gain_db);

                    let g_coeff = if target_linear < *smooth_gain {
                        att_coeff
                    } else {
                        rel_coeff
                    };
                    *smooth_gain = g_coeff * *smooth_gain + (1.0 - g_coeff) * target_linear;
                    *smooth_gain = crate::dsp::zdf_ladder::flush_denormal(*smooth_gain);

                    let wet = dry * *smooth_gain * gain_val;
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
    use alloc::vec::Vec;
    use core::f32::consts::PI;

    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    #[test]
    fn test_upward_compressor_boosts_quiet_tail_without_modifying_peaks() {
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(48000.0, 2, 0);
        let sr = 48000.0f32;

        let mut node = UpwardCompressorNode {
            sample_rate: sr,
            ..Default::default()
        };

        let block_size = 256;
        let num_blocks = 64;
        let total_samples = block_size * num_blocks;

        // Configuration:
        // threshold = -20 dBFS, ratio = 2.5, max_boost = 18 dB, knee = 0 dB
        // Slope = 1 - 1/2.5 = 0.6
        // At 0 dBFS peak: boost = 0.0 dB
        // At -40 dBFS tail: boost = 0.6 * (-20 - (-40)) = +12.0 dB
        let thresh_db = -20.0f32;
        let ratio_val = 2.5f32;
        let max_boost = 18.0f32;

        // Signal 1: Peak burst at 0 dBFS (amplitude 1.0) for first 512 samples
        // Signal 2: Tail decaying to steady -40 dBFS (amplitude 0.01) after sample 2048
        let mut in_samples = vec![0.0f32; total_samples];
        for (i, s) in in_samples.iter_mut().enumerate().take(total_samples) {
            let t = i as f32 / sr;
            let sine = (2.0 * PI * 1000.0 * t).sin();
            if i < 512 {
                *s = sine * 1.0; // 0 dBFS peak
            } else if i < 2048 {
                let fade_t = (i - 512) as f32 / (2048 - 512) as f32;
                let amp = 1.0 * (1.0 - fade_t) + 0.01 * fade_t;
                *s = sine * amp;
            } else {
                *s = sine * 0.01; // -40 dBFS quiet steady tail
            }
        }

        let mut out_samples = Vec::new();
        for block_idx in 0..num_blocks {
            let mut in_buf = pool.get_audio_buffer(block_size, 2);
            let raw = in_buf.as_raw_mut();
            for i in 0..block_size {
                let s = in_samples[block_idx * block_size + i];
                raw[i * 2] = s;
                raw[i * 2 + 1] = s;
            }
            let inputs = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(thresh_db),
                DataValue::Control(ratio_val),
                DataValue::Control(0.005), // fast attack (5 ms)
                DataValue::Control(0.040), // fast release (40 ms)
                DataValue::Control(max_boost),
                DataValue::Control(0.0), // hard knee
                DataValue::Control(1.0), // mix 100%
                DataValue::Control(1.0), // gain 1.0
            ]);
            let outputs = node.process_buffer(inputs, block_size, &mut pool, &context);
            let DataValue::Audio(out_buf) = &outputs[0] else {
                panic!("expected audio")
            };
            out_samples.extend_from_slice(out_buf.as_raw());
        }

        // Peak measurement at steady state of burst (frames 256..512 -> stereo floats 512..1024)
        let peak_in = in_samples[256..512]
            .iter()
            .fold(0.0f32, |m, &s| m.max(s.abs()));
        let peak_out = out_samples[512..1024]
            .iter()
            .fold(0.0f32, |m, &s| m.max(s.abs()));
        let peak_delta_db = (20.0f32 * (peak_out / peak_in).log10()).abs();

        // Tail measurement at steady state (samples 12000..14000 -> floats 24000..28000)
        let tail_in = in_samples[12000..14000]
            .iter()
            .fold(0.0f32, |m, &s| m.max(s.abs()));
        let tail_out = out_samples[24000..28000]
            .iter()
            .fold(0.0f32, |m, &s| m.max(s.abs()));
        let tail_boost_db = 20.0f32 * (tail_out / tail_in).log10();

        assert!(
            peak_delta_db < 0.2,
            "Peak transient at 0 dBFS must remain unmodified (< 0.2 dB delta), got {peak_delta_db:.3} dB"
        );
        assert!(
            (tail_boost_db - 12.0f32).abs() < 0.8,
            "Quiet tail at -40 dBFS must be boosted by +12.0 dB (+/- 0.8 dB), got {tail_boost_db:.2} dB"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
