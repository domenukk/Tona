use crate::{
    dsp::filter::{FilterType, LiteSvf},
    fast_math::FastMathExt,
};

/// A bipolar macro-knob filter for DJ applications.
/// Knob < 0.5 = Low Pass
/// Knob > 0.5 = High Pass
/// Resonance increases near the 0.5 crossover.
#[derive(Debug, Clone, Default)]
pub struct DjFilter {
    svf: LiteSvf,
}

impl DjFilter {
    #[inline]
    #[must_use]
    pub fn new() -> Self {
        Self {
            svf: LiteSvf::default(),
        }
    }

    #[inline]
    pub const fn reset(&mut self) {
        self.svf.reset();
    }

    /// Sets the filter parameters based on a 0.0 to 1.0 macro knob.
    pub fn set_params(&mut self, color: f32, sample_rate: f32) {
        let color = if color.is_finite() {
            color.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let sample_rate = if sample_rate.is_finite() && sample_rate > 1.0 {
            sample_rate
        } else {
            44100.0
        };
        let neutral = 0.5;

        // Resonance Q increases near the crossover (0.5): Butterworth at extremes, +2.0 near center
        let distance_to_center = (color - neutral).abs() * 2.0; // 0.0 at center, 1.0 at extremes
        let proximity = 1.0 - distance_to_center;
        let q = crate::dsp::filter::BUTTERWORTH_Q + proximity * proximity * 2.0;

        let (cutoff, ftype) = if color < neutral {
            // Low Pass: from 20 Hz (color=0.0) to 20000 Hz (color=0.5)
            let amt = color / neutral;
            let cutoff = 20.0 * (1000.0f32).fast_powf(amt);
            (
                (sample_rate * 0.49).min(cutoff.clamp(
                    crate::constants::MIN_CUTOFF_HZ,
                    crate::constants::MAX_CUTOFF_HZ,
                )),
                FilterType::Lowpass,
            )
        } else {
            // High Pass: from 20 Hz (color=0.5) to 20000 Hz (color=1.0)
            let amt = (color - neutral) / neutral;
            let cutoff = 20.0 * (1000.0f32).fast_powf(amt);
            (
                (sample_rate * 0.49).min(cutoff.clamp(
                    crate::constants::MIN_CUTOFF_HZ,
                    crate::constants::MAX_CUTOFF_HZ,
                )),
                FilterType::Highpass,
            )
        };

        self.svf.set_svf_q(cutoff, q, ftype, sample_rate);
    }

    /// Processes a single sample.
    #[inline]
    pub fn process(&mut self, in_sample: f32, color: f32) -> f32 {
        let filtered = self.svf.process(in_sample);
        let distance = (color - 0.5).abs();
        if distance < 0.02 {
            return in_sample;
        }
        // Smooth crossfade between 0.02 and 0.05 to avoid clicks
        if distance < 0.05 {
            let blend = (distance - 0.02) / 0.03;
            return in_sample * (1.0 - blend) + filtered * blend;
        }
        filtered
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bypass dead-zone threshold around 0.5.
    const BYPASS_THRESHOLD: f32 = 0.02;

    #[test]
    fn test_dj_filter_new_default() {
        let f = DjFilter::new();
        let f2 = DjFilter::default();
        // Both constructors should produce equivalent state
        assert_eq!(format!("{f:?}"), format!("{f2:?}"));
    }

    #[test]
    fn test_bypass_near_center() {
        let mut filter = DjFilter::new();
        filter.set_params(0.5, 44100.0);

        // Near center, the filter should pass the input signal unchanged
        let input = 0.75;
        let output = filter.process(input, 0.5);
        assert_eq!(output, input, "Should bypass at color=0.5");

        let output2 = filter.process(input, 0.5 + BYPASS_THRESHOLD * 0.5);
        assert_eq!(output2, input, "Should still bypass within dead-zone");
    }

    #[test]
    fn test_lowpass_at_zero() {
        let mut filter = DjFilter::new();
        filter.set_params(0.0, 44100.0);

        // Feed a high-frequency signal (half Nyquist) through a very low LP cutoff
        let mut out_energy = 0.0f32;
        for i in 0..2000 {
            let sample = if i % 2 == 0 { 1.0 } else { -1.0 }; // Nyquist tone
            let out = filter.process(sample, 0.0);
            if i > 500 {
                out_energy += out * out;
            }
        }
        // Most energy should be filtered out
        assert!(
            out_energy < 10.0,
            "LP at color=0.0 should attenuate Nyquist tone, got energy {out_energy}"
        );
    }

    #[test]
    fn test_highpass_at_one() {
        let mut filter = DjFilter::new();
        filter.set_params(1.0, 44100.0);

        // Feed DC through a high HP cutoff
        let mut out_sum = 0.0f32;
        for i in 0..2000 {
            let out = filter.process(1.0, 1.0);
            if i > 500 {
                out_sum += out.abs();
            }
        }
        let avg = out_sum / 1500.0;
        // DC should be heavily attenuated by the highpass
        assert!(
            avg < 0.1,
            "HP at color=1.0 should attenuate DC, got avg {avg}"
        );
    }

    #[test]
    fn test_reset_clears_state() {
        let mut filter = DjFilter::new();
        filter.set_params(0.2, 44100.0);

        // Process some samples to build up internal state
        for _ in 0..100 {
            filter.process(1.0, 0.2);
        }

        filter.reset();

        // After reset, processing zero input should yield zero output
        let out = filter.process(0.0, 0.2);
        assert_eq!(out, 0.0, "After reset, zero input should give zero output");
    }
}
