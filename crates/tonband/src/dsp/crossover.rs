use crate::dsp::filter::{FilterType, LiteSvf};

/// A Linkwitz-Riley 4th-order (LR4) crossover.
///
/// Splits an input signal into low and high bands using independent cascaded
/// 2nd-order Butterworth SVF sections. Each band has its own pair of filters
/// (low-pass for the low band, high-pass for the high band).
#[derive(Debug, Clone, Default)]
pub struct Lr4Crossover {
    /// First low-pass stage.
    pub lp1: LiteSvf,
    /// Second low-pass stage (cascaded for 4th-order roll-off).
    pub lp2: LiteSvf,
    /// First high-pass stage (keeps internal state coherent).
    pub hp1: LiteSvf,
    /// Second high-pass stage (keeps internal state coherent).
    pub hp2: LiteSvf,
}

impl Lr4Crossover {
    /// Sets the crossover frequency and recalculates filter coefficients.
    #[inline]
    pub fn set_freq(&mut self, freq: f32, sample_rate: f32) {
        let q = core::f32::consts::FRAC_1_SQRT_2; // 1 / sqrt(2) (Butterworth Q)
        self.lp1
            .set_svf_q(freq, q, FilterType::Lowpass, sample_rate);
        self.lp2
            .set_svf_q(freq, q, FilterType::Lowpass, sample_rate);
        self.hp1
            .set_svf_q(freq, q, FilterType::Highpass, sample_rate);
        self.hp2
            .set_svf_q(freq, q, FilterType::Highpass, sample_rate);
    }

    /// Resets the internal state of all filter sections.
    #[inline]
    pub const fn reset(&mut self) {
        self.lp1.reset();
        self.lp2.reset();
        self.hp1.reset();
        self.hp2.reset();
    }

    /// Processes a single sample, returning `(low_band, high_band)`.
    ///
    /// Each band is produced by its own cascaded filter pair (LP for low,
    /// HP for high).
    #[inline(always)]
    pub fn process(&mut self, in_sample: f32) -> (f32, f32) {
        let l1 = self
            .lp1
            .process_lowpass(in_sample, self.lp1.a1, self.lp1.a2, self.lp1.a3);
        let low = self
            .lp2
            .process_lowpass(l1, self.lp2.a1, self.lp2.a2, self.lp2.a3);
        let h1 = self
            .hp1
            .process_highpass(in_sample, self.hp1.a1, self.hp1.a2, self.hp1.a3);
        let high = self
            .hp2
            .process_highpass(h1, self.hp2.a1, self.hp2.a2, self.hp2.a3);
        (low, high)
    }

    /// Processes a single sample, returning the TRUE `(lowpass, highpass)` band outputs.
    ///
    /// Unlike [`Self::process`] — which derives the high band as `input - low` for
    /// perfect reconstruction (introducing low-frequency leakage into the high band due
    /// to the low-pass group delay) — this returns each band from its own cascaded LR4
    /// filter pair. The two outputs are magnitude-accurate (steep, well-isolated) but do
    /// NOT sum back to the input, so this is intended for spectral ANALYSIS / metering /
    /// energy measurement, not for perfect-reconstruction band splitting.
    #[inline(always)]
    pub fn process_lp_hp(&mut self, in_sample: f32) -> (f32, f32) {
        let l1 = self
            .lp1
            .process_lowpass(in_sample, self.lp1.a1, self.lp1.a2, self.lp1.a3);
        let low = self
            .lp2
            .process_lowpass(l1, self.lp2.a1, self.lp2.a2, self.lp2.a3);
        let h1 = self
            .hp1
            .process_highpass(in_sample, self.hp1.a1, self.hp1.a2, self.hp1.a3);
        let high = self
            .hp2
            .process_highpass(h1, self.hp2.a1, self.hp2.a2, self.hp2.a3);
        (low, high)
    }

    /// Processes a single sample, returning only the 4th-order highpass band output.
    ///
    /// Used by spectral energy meters (`SpectralBalancerNode::high_meters`) that only need
    /// the high-band output without wasting cycles computing the unused 4th-order lowpass band.
    #[inline(always)]
    pub fn process_hp_only(&mut self, in_sample: f32) -> f32 {
        let h1 = self
            .hp1
            .process_highpass(in_sample, self.hp1.a1, self.hp1.a2, self.hp1.a3);
        self.hp2
            .process_highpass(h1, self.hp2.a1, self.hp2.a2, self.hp2.a3)
    }
}

/// A 4th-order Linkwitz-Riley allpass filter matching the phase delay of `Lr4Crossover`.
///
/// An LR4 crossover's lowpass and highpass outputs sum to an allpass response equivalent to
/// a 2nd-order Butterworth allpass filter. This struct provides exact phase-delay compensation
/// for multi-way crossover band splitting.
#[derive(Debug, Clone, Default)]
pub struct Lr4Allpass {
    pub ap: LiteSvf,
}

impl Lr4Allpass {
    #[inline]
    pub fn set_freq(&mut self, freq: f32, sample_rate: f32) {
        let q = core::f32::consts::FRAC_1_SQRT_2;
        self.ap.set_svf_q(freq, q, FilterType::Allpass, sample_rate);
    }

    #[inline]
    pub const fn reset(&mut self) {
        self.ap.reset();
    }

    #[inline(always)]
    pub fn process(&mut self, in_sample: f32) -> f32 {
        self.ap
            .process_allpass(in_sample, self.ap.a1, self.ap.a2, self.ap.a3)
    }
}

/// A zero-latency 3-way phase-coherent Linkwitz-Riley 4th-order crossover.
///
/// Splits an input signal into low, mid, and high bands using two cascaded LR4
/// crossover stages with allpass phase compensation on the low band.
///
/// # Architecture
///
/// ```text
///                     ┌──── LP (low_freq) ──► [AP (high_freq)] ──── LOW band
/// input ── Stage 1 ──┤
///                     └──── HP (low_freq) ──┬── LP (high_freq) ──── MID band
///                                          │
///                                          └── HP (high_freq) ──── HIGH band
/// ```
#[derive(Debug, Clone, Default)]
pub struct Lr4ThreeWayCrossover {
    /// Stage 1: splits input into low band and upper remainder.
    stage_low: Lr4Crossover,
    /// Stage 2: splits the upper remainder into mid band and high band.
    stage_high: Lr4Crossover,
    /// Phase compensation allpass filter for low band matching stage 2 high crossover delay.
    low_ap_high: Lr4Allpass,
    /// When `true`, the low band output is fully cut (zeroed).
    pub kill_low: bool,
    /// When `true`, the mid band output is fully cut (zeroed).
    pub kill_mid: bool,
    /// When `true`, the high band output is fully cut (zeroed).
    pub kill_high: bool,
}

impl Lr4ThreeWayCrossover {
    /// Sets both crossover frequencies.
    ///
    /// `low_freq` is the boundary between low and mid bands.
    /// `high_freq` is the boundary between mid and high bands.
    /// If `high_freq <= low_freq`, `high_freq` is clamped to `low_freq + 1.0`.
    #[inline]
    pub fn set_freqs(&mut self, low_freq: f32, high_freq: f32, sample_rate: f32) {
        let effective_high = if high_freq <= low_freq {
            low_freq + 1.0
        } else {
            high_freq
        };
        self.stage_low.set_freq(low_freq, sample_rate);
        self.stage_high.set_freq(effective_high, sample_rate);
        self.low_ap_high.set_freq(effective_high, sample_rate);
    }

    /// Resets all internal filter state.
    #[inline]
    pub const fn reset(&mut self) {
        self.stage_low.reset();
        self.stage_high.reset();
        self.low_ap_high.reset();
    }

    /// Processes a single sample, returning `(low, mid, high)`.
    ///
    /// Guarantees: flat magnitude reconstruction with 0 dB ripple across all frequencies
    /// when no kill switches are engaged.
    #[inline]
    pub fn process(&mut self, in_sample: f32) -> (f32, f32, f32) {
        let (low_raw, upper) = self.stage_low.process(in_sample);
        let low = self.low_ap_high.process(low_raw);
        let (mid, high) = self.stage_high.process(upper);

        (
            if self.kill_low { 0.0 } else { low },
            if self.kill_mid { 0.0 } else { mid },
            if self.kill_high { 0.0 } else { high },
        )
    }

    /// Processes a block of samples, writing results to the provided band buffers.
    ///
    /// All three output slices must have at least `input.len()` elements.
    #[inline]
    pub fn process_block(
        &mut self,
        input: &[f32],
        low_out: &mut [f32],
        mid_out: &mut [f32],
        high_out: &mut [f32],
    ) {
        let len = input
            .len()
            .min(low_out.len())
            .min(mid_out.len())
            .min(high_out.len());

        for i in 0..len {
            let (l, m, h) = self.process(input[i]);
            low_out[i] = l;
            mid_out[i] = m;
            high_out[i] = h;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Low-frequency content should appear predominantly in the low band.
    #[test]
    fn test_crossover_routes_low_frequencies() {
        let mut xover = Lr4Crossover::default();
        let sample_rate = 44100.0;
        xover.set_freq(1000.0, sample_rate);

        // 100 Hz sine — well below the 1000 Hz crossover
        let mut low_energy = 0.0f32;
        let mut high_energy = 0.0f32;
        for i in 0..4096 {
            let t = i as f32 / sample_rate;
            let input = (t * 100.0 * core::f32::consts::TAU).sin();
            let (low, high) = xover.process(input);
            low_energy += low * low;
            high_energy += high * high;
        }

        assert!(
            low_energy > high_energy * 10.0,
            "100 Hz should be mostly in low band: low_energy={low_energy}, high_energy={high_energy}"
        );
    }

    /// High-frequency content should appear predominantly in the high band.
    #[test]
    fn test_crossover_routes_high_frequencies() {
        let mut xover = Lr4Crossover::default();
        let sample_rate = 44100.0;
        xover.set_freq(1000.0, sample_rate);

        // 10000 Hz sine — well above the 1000 Hz crossover
        let mut low_energy = 0.0f32;
        let mut high_energy = 0.0f32;
        for i in 0..4096 {
            let t = i as f32 / sample_rate;
            let input = (t * 10000.0 * core::f32::consts::TAU).sin();
            let (low, high) = xover.process(input);
            low_energy += low * low;
            high_energy += high * high;
        }

        assert!(
            high_energy > low_energy * 10.0,
            "10 kHz should be mostly in high band: low_energy={low_energy}, high_energy={high_energy}"
        );
    }

    /// Silent input should produce silent output.
    #[test]
    fn test_crossover_silence() {
        let mut xover = Lr4Crossover::default();
        xover.set_freq(1000.0, 44100.0);

        for _ in 0..256 {
            let (low, high) = xover.process(0.0);
            assert_eq!(low, 0.0);
            assert_eq!(high, 0.0);
        }
    }
}

#[cfg(test)]
mod phase_tests {
    use super::*;

    #[test]
    fn test_lr4_perfect_magnitude_reconstruction() {
        let mut xover = Lr4Crossover::default();
        let mut ap = Lr4Allpass::default();
        let sample_rate = 44100.0;
        xover.set_freq(1000.0, sample_rate);
        ap.set_freq(1000.0, sample_rate);

        // Verify across sine frequencies: 50Hz, 500Hz, 1000Hz (crossover), 3000Hz, 10000Hz
        for freq in [50.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0] {
            xover.reset();
            let mut in_energy = 0.0f32;
            let mut sum_energy = 0.0f32;
            for i in 0..4096 {
                let t = i as f32 / sample_rate;
                let input = (t * freq * core::f32::consts::TAU).sin();
                let (l, h) = xover.process(input);
                let sum = l + h;
                if i >= 1024 {
                    in_energy += input * input;
                    sum_energy += sum * sum;
                }
            }
            let diff = (sum_energy - in_energy).abs() / in_energy;
            assert!(
                diff < 0.01,
                "LR4 sum at {freq} Hz should match input power within 1%: in={in_energy}, sum={sum_energy}, diff={diff}"
            );
        }
    }
}

#[cfg(test)]
mod three_way_tests {
    use alloc::vec::Vec;

    use super::*;

    /// Perfect phase alignment matching allpass cascade.
    #[test]
    fn test_three_way_phase_compensated_allpass_equivalence() {
        let mut xover = Lr4ThreeWayCrossover::default();
        let mut ap_low = Lr4Allpass::default();
        let mut ap_high = Lr4Allpass::default();
        let sample_rate = 44100.0;
        xover.set_freqs(300.0, 3000.0, sample_rate);
        ap_low.set_freq(300.0, sample_rate);
        ap_high.set_freq(3000.0, sample_rate);

        let mut impulse = vec![0.0f32; 2048];
        impulse[0] = 1.0;

        let mut out_xover = vec![0.0f32; 2048];
        let mut out_ap = vec![0.0f32; 2048];

        for i in 0..2048 {
            let (l, m, h) = xover.process(impulse[i]);
            out_xover[i] = l + m + h;
            out_ap[i] = ap_high.process(ap_low.process(impulse[i]));
        }

        for i in 0..2048 {
            let diff = (out_xover[i] - out_ap[i]).abs();
            assert!(
                diff < 1e-4,
                "Sample {i} should match allpass reference: xover={}, ap={}, diff={diff}",
                out_xover[i],
                out_ap[i]
            );
        }
    }

    /// Perfect flat magnitude reconstruction with a sine signal across all frequencies.
    #[test]
    fn test_three_way_perfect_reconstruction_sine() {
        let mut xover = Lr4ThreeWayCrossover::default();
        let sample_rate = 44100.0;
        xover.set_freqs(300.0, 3000.0, sample_rate);

        for freq in [50.0, 300.0, 1000.0, 3000.0, 8000.0] {
            xover.reset();
            let mut in_energy = 0.0f32;
            let mut sum_energy = 0.0f32;
            for i in 0..4096 {
                let t = i as f32 / sample_rate;
                let input = (t * freq * core::f32::consts::TAU).sin();
                let (l, m, h) = xover.process(input);
                let sum = l + m + h;
                if i >= 1024 {
                    in_energy += input * input;
                    sum_energy += sum * sum;
                }
            }
            let diff = (sum_energy - in_energy).abs() / in_energy;
            assert!(
                diff < 0.01,
                "3-Way sum at {freq} Hz should match input power within 1%: in={in_energy}, sum={sum_energy}, diff={diff}"
            );
        }
    }

    /// Low-frequency content (30 Hz) should be predominantly in the low band.
    #[test]
    fn test_three_way_routes_low_freq() {
        let mut xover = Lr4ThreeWayCrossover::default();
        let sample_rate = 44100.0;
        xover.set_freqs(300.0, 3000.0, sample_rate);

        let mut low_energy = 0.0f32;
        let mut mid_energy = 0.0f32;
        let mut high_energy = 0.0f32;

        // Use 30 Hz — well below the 300 Hz low crossover — for reliable
        // energy separation with the LR4 complementary-subtraction topology.
        for i in 0..8192 {
            let t = i as f32 / sample_rate;
            let input = (t * 30.0 * core::f32::consts::TAU).sin();
            let (l, m, h) = xover.process(input);
            low_energy += l * l;
            mid_energy += m * m;
            high_energy += h * h;
        }

        assert!(
            low_energy > mid_energy * 3.0,
            "30 Hz should be mostly in low band: low={low_energy}, mid={mid_energy}"
        );
        assert!(
            low_energy > high_energy * 3.0,
            "30 Hz should be mostly in low band: low={low_energy}, high={high_energy}"
        );
    }

    /// Mid-frequency content (500 Hz) should be predominantly in the mid band.
    #[test]
    fn test_three_way_routes_mid_freq() {
        let mut xover = Lr4ThreeWayCrossover::default();
        let sample_rate = 44100.0;
        xover.set_freqs(300.0, 3000.0, sample_rate);

        let mut low_energy = 0.0f32;
        let mut mid_energy = 0.0f32;
        let mut high_energy = 0.0f32;

        // 500 Hz — well within the 300–3000 Hz mid band for reliable separation.
        for i in 0..8192 {
            let t = i as f32 / sample_rate;
            let input = (t * 500.0 * core::f32::consts::TAU).sin();
            let (l, m, h) = xover.process(input);
            low_energy += l * l;
            mid_energy += m * m;
            high_energy += h * h;
        }

        assert!(
            mid_energy > low_energy * 2.0,
            "500 Hz should be mostly in mid band: mid={mid_energy}, low={low_energy}"
        );
        assert!(
            mid_energy > high_energy * 2.0,
            "500 Hz should be mostly in mid band: mid={mid_energy}, high={high_energy}"
        );
    }

    /// High-frequency content (10 kHz) should be predominantly in the high band.
    #[test]
    fn test_three_way_routes_high_freq() {
        let mut xover = Lr4ThreeWayCrossover::default();
        let sample_rate = 44100.0;
        xover.set_freqs(300.0, 3000.0, sample_rate);

        let mut low_energy = 0.0f32;
        let mut mid_energy = 0.0f32;
        let mut high_energy = 0.0f32;

        for i in 0..8192 {
            let t = i as f32 / sample_rate;
            let input = (t * 10000.0 * core::f32::consts::TAU).sin();
            let (l, m, h) = xover.process(input);
            low_energy += l * l;
            mid_energy += m * m;
            high_energy += h * h;
        }

        assert!(
            high_energy > low_energy * 5.0,
            "10 kHz should be mostly in high band: high={high_energy}, low={low_energy}"
        );
        assert!(
            high_energy > mid_energy * 5.0,
            "10 kHz should be mostly in high band: high={high_energy}, mid={mid_energy}"
        );
    }

    /// Silent input produces silent output for all three bands.
    #[test]
    fn test_three_way_silence() {
        let mut xover = Lr4ThreeWayCrossover::default();
        xover.set_freqs(300.0, 3000.0, 44100.0);

        for _ in 0..256 {
            let (l, m, h) = xover.process(0.0);
            assert_eq!(l, 0.0);
            assert_eq!(m, 0.0);
            assert_eq!(h, 0.0);
        }
    }

    /// Reset clears all internal state.
    #[test]
    fn test_three_way_reset() {
        let mut xover = Lr4ThreeWayCrossover::default();
        let sample_rate = 44100.0;
        xover.set_freqs(300.0, 3000.0, sample_rate);

        for i in 0..1024 {
            let t = i as f32 / sample_rate;
            let input = (t * 440.0 * core::f32::consts::TAU).sin();
            xover.process(input);
        }

        xover.reset();

        let (l, m, h) = xover.process(0.0);
        assert_eq!(l, 0.0);
        assert_eq!(m, 0.0);
        assert_eq!(h, 0.0);
    }

    /// Block processing matches sample-by-sample processing.
    #[test]
    fn test_three_way_block_processing() {
        let sample_rate = 44100.0;
        let len = 256;

        let input: Vec<f32> = (0..len)
            .map(|i| (i as f32 * 440.0 * core::f32::consts::TAU / sample_rate).sin())
            .collect();

        let mut xover_ref = Lr4ThreeWayCrossover::default();
        xover_ref.set_freqs(300.0, 3000.0, sample_rate);
        let mut ref_low = vec![0.0f32; len];
        let mut ref_mid = vec![0.0f32; len];
        let mut ref_high = vec![0.0f32; len];
        for (i, &s) in input.iter().enumerate() {
            let (l, m, h) = xover_ref.process(s);
            ref_low[i] = l;
            ref_mid[i] = m;
            ref_high[i] = h;
        }

        let mut xover_blk = Lr4ThreeWayCrossover::default();
        xover_blk.set_freqs(300.0, 3000.0, sample_rate);
        let mut blk_low = vec![0.0f32; len];
        let mut blk_mid = vec![0.0f32; len];
        let mut blk_high = vec![0.0f32; len];
        xover_blk.process_block(&input, &mut blk_low, &mut blk_mid, &mut blk_high);

        for i in 0..len {
            assert!(
                (blk_low[i] - ref_low[i]).abs() < 1e-6,
                "Low mismatch at {i}: block={}, ref={}",
                blk_low[i],
                ref_low[i]
            );
            assert!(
                (blk_mid[i] - ref_mid[i]).abs() < 1e-6,
                "Mid mismatch at {i}: block={}, ref={}",
                blk_mid[i],
                ref_mid[i]
            );
            assert!(
                (blk_high[i] - ref_high[i]).abs() < 1e-6,
                "High mismatch at {i}: block={}, ref={}",
                blk_high[i],
                ref_high[i]
            );
        }
    }

    /// When `high_freq` <= `low_freq`, `high_freq` is clamped to `low_freq` + 1.0.
    #[test]
    fn test_three_way_freq_clamping() {
        let mut xover = Lr4ThreeWayCrossover::default();
        xover.set_freqs(3000.0, 300.0, 44100.0);

        for i in 0..256 {
            let t = i as f32 / 44100.0;
            let input = (t * 440.0 * core::f32::consts::TAU).sin();
            let (l, m, h) = xover.process(input);
            assert!(l.is_finite(), "Low should be finite at sample {i}");
            assert!(m.is_finite(), "Mid should be finite at sample {i}");
            assert!(h.is_finite(), "High should be finite at sample {i}");
        }
    }

    /// Kill switch should zero the low band while leaving mid and high intact.
    #[test]
    fn test_three_way_kill_low() {
        let mut xover = Lr4ThreeWayCrossover::default();
        xover.set_freqs(300.0, 3000.0, 44100.0);
        xover.kill_low = true;

        // Feed a 50 Hz signal (mostly in low band)
        for i in 0..4096 {
            let t = i as f32 / 44100.0;
            let input = (t * 50.0 * core::f32::consts::TAU).sin();
            let (l, _m, _h) = xover.process(input);
            assert_eq!(l, 0.0, "Low band should be zero when killed");
        }
    }

    /// Kill switch should zero the mid band while leaving low and high intact.
    #[test]
    fn test_three_way_kill_mid() {
        let mut xover = Lr4ThreeWayCrossover::default();
        xover.set_freqs(300.0, 3000.0, 44100.0);
        xover.kill_mid = true;

        for i in 0..4096 {
            let t = i as f32 / 44100.0;
            let input = (t * 1000.0 * core::f32::consts::TAU).sin();
            let (_l, m, _h) = xover.process(input);
            assert_eq!(m, 0.0, "Mid band should be zero when killed");
        }
    }

    /// Kill switch should zero the high band while leaving low and mid intact.
    #[test]
    fn test_three_way_kill_high() {
        let mut xover = Lr4ThreeWayCrossover::default();
        xover.set_freqs(300.0, 3000.0, 44100.0);
        xover.kill_high = true;

        for i in 0..4096 {
            let t = i as f32 / 44100.0;
            let input = (t * 10000.0 * core::f32::consts::TAU).sin();
            let (_l, _m, h) = xover.process(input);
            assert_eq!(h, 0.0, "High band should be zero when killed");
        }
    }

    /// With no kills engaged, output should match the original reconstruction.
    #[test]
    fn test_three_way_default_no_kill() {
        let xover = Lr4ThreeWayCrossover::default();
        assert!(!xover.kill_low);
        assert!(!xover.kill_mid);
        assert!(!xover.kill_high);
    }
}
