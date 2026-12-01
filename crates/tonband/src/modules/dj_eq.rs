use alloc::vec::Vec;

use audio_engine_macros::audio_node;

use crate::{
    dsp::crossover::Lr4Crossover,
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
};

#[derive(Debug, Clone, Default)]
pub struct IsolatorChannel {
    pub low_mid: Lr4Crossover,
    pub mid_high: Lr4Crossover,
    // Phase-alignment all-pass for the low band (matches mid_high crossover's phase response)
    pub low_align: Lr4Crossover,
}

impl IsolatorChannel {
    pub fn set_crossovers(&mut self, low_mid_freq: f32, mid_high_freq: f32, sample_rate: f32) {
        self.low_mid.set_freq(low_mid_freq, sample_rate);
        self.mid_high.set_freq(mid_high_freq, sample_rate);
        self.low_align.set_freq(mid_high_freq, sample_rate);
    }

    pub fn process(&mut self, in_sample: f32, low_gain: f32, mid_gain: f32, high_gain: f32) -> f32 {
        // Split into Low and (Mid + High)
        let (low, mid_high) = self.low_mid.process(in_sample);
        // Split (Mid + High) into Mid and High
        let (mid, high) = self.mid_high.process(mid_high);

        // Phase align the low band with the mid/high bands
        let (low_align_lp, low_align_hp) = self.low_align.process(low);
        let low_aligned = low_align_lp + low_align_hp;

        low_aligned * low_gain + mid * mid_gain + high * high_gain
    }
}

#[audio_node]
#[node(name = "DJ Isolator EQ", doc = "docs/modules/dj_eq.md")]
#[inputs(
    r#in(Audio, required, doc = "Audio In"),
    low(
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        label = "Low",
        doc = "Low Band Gain (0.0 = Kill, 0.5 = Unity, 1.0 = +6dB)"
    ),
    mid(
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        label = "Mid",
        doc = "Mid Band Gain (0.0 = Kill, 0.5 = Unity, 1.0 = +6dB)"
    ),
    high(
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        label = "High",
        doc = "High Band Gain (0.0 = Kill, 0.5 = Unity, 1.0 = +6dB)"
    ),
    low_mid_freq(
        Control,
        default = 250.0,
        min = 50.0,
        max = 1000.0,
        unit = "Hz",
        label = "Low/Mid Xover",
        doc = "Low/Mid Crossover Freq"
    ),
    mid_high_freq(
        Control,
        default = 2500.0,
        min = 1000.0,
        max = 10000.0,
        unit = "Hz",
        label = "Mid/High Xover",
        doc = "Mid/High Crossover Freq"
    )
)]
#[outputs(out(Audio, required, doc = "Audio Out"))]
#[derive(Debug)]
pub struct DjEqNode {
    pub channels: Vec<IsolatorChannel>,
    pub last_lm_freq: f32,
    pub last_mh_freq: f32,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
    pub low_mid_freq: f32,
    pub mid_high_freq: f32,
    pub smoothed_low_gain: f32,
    pub smoothed_mid_gain: f32,
    pub smoothed_high_gain: f32,
    pub smoother_initialized: bool,
}

impl Default for DjEqNode {
    fn default() -> Self {
        Self {
            channels: Vec::new(),
            last_lm_freq: -1.0,
            last_mh_freq: -1.0,
            low: 0.5,
            mid: 0.5,
            high: 0.5,
            low_mid_freq: 250.0,
            mid_high_freq: 2500.0,
            smoothed_low_gain: 1.0,
            smoothed_mid_gain: 1.0,
            smoothed_high_gain: 1.0,
            smoother_initialized: false,
        }
    }
}

const PREALLOC_DJ_EQ_CHANNELS: usize = 8;

impl DjEqNode {
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::sample_rate_f32(sample_rate).max(1.0);
        if self.channels.len() < PREALLOC_DJ_EQ_CHANNELS {
            self.channels
                .resize(PREALLOC_DJ_EQ_CHANNELS, IsolatorChannel::default());
        }
        for ch in &mut self.channels {
            ch.set_crossovers(self.low_mid_freq, self.mid_high_freq, sr);
        }
        self.last_lm_freq = self.low_mid_freq;
        self.last_mh_freq = self.mid_high_freq;
    }

    pub fn reset_impl(&mut self) {
        for ch in &mut self.channels {
            ch.low_mid.reset();
            ch.mid_high.reset();
            ch.low_align.reset();
        }
        self.smoother_initialized = false;
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    pub(crate) fn process(
        &mut self,
        inputs: DjEqNodeInputs,
        outputs: &mut DjEqNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let channels = context.channels;
        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);

        let _guard = crate::dsp::ScopedFlushDenormal::new();

        if self.channels.len() < channels {
            self.channels.resize(channels, IsolatorChannel::default());
            // Force parameter update
            self.last_lm_freq = -1.0;
        }

        let mut audio_in = inputs.r#in.unwrap_or_zeroed(frames, channels, pool);

        if audio_in.frames() != frames || audio_in.channels() != channels {
            audio_in.resize(frames, channels, 0.0);
        }

        let raw = audio_in.as_raw_mut();

        // Convert 0..1 knob to gain: 0→kill, 0.5→unity, 1→+6dB
        let calc_gain = |knob: f32| -> f32 {
            if knob <= 0.01 {
                return 0.0;
            }
            if knob < 0.5 {
                // Map 0.0..0.5 to 0.0..1.0 using a curve for smooth fading
                let k = knob * 2.0;
                k * k // Quadratic curve for attenuation
            } else {
                // Map 0.5..1.0 to 1.0..2.0
                1.0 + (knob - 0.5) * 2.0
            }
        };

        let is_constant = inputs.low.is_constant()
            && inputs.mid.is_constant()
            && inputs.high.is_constant()
            && inputs.low_mid_freq.is_constant()
            && inputs.mid_high_freq.is_constant();

        let smooth_alpha = (1.0
            - crate::fast_math::fast_exp(-1.0 / (0.0025 * sample_rate.max(1000.0))))
        .clamp(0.0, 1.0);

        if is_constant {
            let lm_freq = inputs.low_mid_freq.base();
            let mh_freq = inputs.mid_high_freq.base();

            if (lm_freq - self.last_lm_freq).abs() > 0.1
                || (mh_freq - self.last_mh_freq).abs() > 0.1
            {
                for ch in &mut self.channels {
                    ch.set_crossovers(lm_freq, mh_freq, sample_rate);
                }
                self.last_lm_freq = lm_freq;
                self.last_mh_freq = mh_freq;
            }

            let target_low = calc_gain(inputs.low.base());
            let target_mid = calc_gain(inputs.mid.base());
            let target_high = calc_gain(inputs.high.base());
            if !self.smoother_initialized {
                self.smoothed_low_gain = target_low;
                self.smoothed_mid_gain = target_mid;
                self.smoothed_high_gain = target_high;
                self.smoother_initialized = true;
            }

            for i in 0..frames {
                self.smoothed_low_gain += smooth_alpha * (target_low - self.smoothed_low_gain);
                self.smoothed_mid_gain += smooth_alpha * (target_mid - self.smoothed_mid_gain);
                self.smoothed_high_gain += smooth_alpha * (target_high - self.smoothed_high_gain);
                let low_gain = self.smoothed_low_gain;
                let mid_gain = self.smoothed_mid_gain;
                let high_gain = self.smoothed_high_gain;
                for (ch, chan) in self.channels.iter_mut().enumerate().take(channels) {
                    let idx = i * channels + ch;
                    raw[idx] = chan.process(raw[idx], low_gain, mid_gain, high_gain);
                }
            }
        } else {
            if !self.smoother_initialized {
                self.smoothed_low_gain = calc_gain(inputs.low.at(0));
                self.smoothed_mid_gain = calc_gain(inputs.mid.at(0));
                self.smoothed_high_gain = calc_gain(inputs.high.at(0));
                self.smoother_initialized = true;
            }
            for i in 0..frames {
                let lm_freq = inputs.low_mid_freq.at(i);
                let mh_freq = inputs.mid_high_freq.at(i);

                if (lm_freq - self.last_lm_freq).abs() > 0.1
                    || (mh_freq - self.last_mh_freq).abs() > 0.1
                {
                    for ch in &mut self.channels {
                        ch.set_crossovers(lm_freq, mh_freq, sample_rate);
                    }
                    self.last_lm_freq = lm_freq;
                    self.last_mh_freq = mh_freq;
                }

                let target_low = calc_gain(inputs.low.at(i));
                let target_mid = calc_gain(inputs.mid.at(i));
                let target_high = calc_gain(inputs.high.at(i));
                self.smoothed_low_gain += smooth_alpha * (target_low - self.smoothed_low_gain);
                self.smoothed_mid_gain += smooth_alpha * (target_mid - self.smoothed_mid_gain);
                self.smoothed_high_gain += smooth_alpha * (target_high - self.smoothed_high_gain);
                let low_gain = self.smoothed_low_gain;
                let mid_gain = self.smoothed_mid_gain;
                let high_gain = self.smoothed_high_gain;

                for (ch, chan) in self.channels.iter_mut().enumerate().take(channels) {
                    let idx = i * channels + ch;
                    raw[idx] = chan.process(raw[idx], low_gain, mid_gain, high_gain);
                }
            }
        }

        outputs.set_out(audio_in, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dj_eq_default() {
        let eq = DjEqNode::default();
        assert_eq!(eq.channels.len(), 0);
        assert_eq!(eq.last_lm_freq, -1.0);
        assert_eq!(eq.last_mh_freq, -1.0);
    }

    #[test]
    fn test_dj_eq_active_voices() {
        let eq = DjEqNode::default();
        assert_eq!(eq.active_voices_impl(), 0);
    }

    #[test]
    fn test_dj_eq_poll_status() {
        let mut eq = DjEqNode::default();
        assert!(eq.poll_status_impl().is_none());
    }

    #[test]
    fn test_isolator_channel_unity_passthrough() {
        let mut ch = IsolatorChannel::default();
        ch.set_crossovers(250.0, 2500.0, 44100.0);

        // With all gains at unity (1.0), the sum of the three bands
        // should reconstruct the original signal after the filter settles.
        let mut output_sum = 0.0f32;
        for i in 0..1000 {
            let input = if i > 100 { 1.0 } else { 0.0 };
            let out = ch.process(input, 1.0, 1.0, 1.0);
            if i > 500 {
                output_sum += out;
            }
        }
        // After settling, DC input of 1.0 should produce output near 1.0
        let avg = output_sum / 500.0;
        assert!(
            (avg - 1.0).abs() < 0.05,
            "Unity passthrough average was {avg}, expected ~1.0"
        );
    }

    #[test]
    fn test_isolator_channel_kill_low() {
        let mut ch = IsolatorChannel::default();
        ch.set_crossovers(250.0, 2500.0, 44100.0);

        // With low gain killed (0.0), a low-frequency signal should be attenuated
        let mut output_sum = 0.0f32;
        for i in 0..2000 {
            // DC is fully in the low band
            let out = ch.process(1.0, 0.0, 1.0, 1.0);
            if i > 1000 {
                output_sum += out.abs();
            }
        }
        let avg = output_sum / 1000.0;
        assert!(
            avg < 0.1,
            "Killing low band should attenuate DC, got avg {avg}"
        );
    }
}
