//! Deterministic hardware audio latency estimation (`no_std`-compatible).

use serde::{Deserialize, Serialize};

use super::options::{HwDuplexMode, HwOptions};

const MILLIS_PER_SECOND: f64 = 1_000.0;

/// Deterministic input, output, and round-trip hardware audio latency in frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HwLatencyEstimate {
    /// Estimated capture-side latency in frames (`0` when [`HwDuplexMode::OutputOnly`]).
    pub input_frames: u32,
    /// Estimated playback-side latency in frames.
    pub output_frames: u32,
    /// Combined round-trip latency (`input_frames + output_frames`) in frames.
    pub roundtrip_frames: u32,
}

impl HwLatencyEstimate {
    /// Converts [`Self::input_frames`] to milliseconds at `sample_rate_hz`.
    #[inline]
    #[must_use]
    pub fn input_ms(self, sample_rate_hz: u32) -> f64 {
        frames_to_ms(self.input_frames, sample_rate_hz)
    }

    /// Converts [`Self::output_frames`] to milliseconds at `sample_rate_hz`.
    #[inline]
    #[must_use]
    pub fn output_ms(self, sample_rate_hz: u32) -> f64 {
        frames_to_ms(self.output_frames, sample_rate_hz)
    }

    /// Converts [`Self::roundtrip_frames`] to milliseconds at `sample_rate_hz`.
    #[inline]
    #[must_use]
    pub fn roundtrip_ms(self, sample_rate_hz: u32) -> f64 {
        frames_to_ms(self.roundtrip_frames, sample_rate_hz)
    }
}

#[inline]
#[must_use]
fn frames_to_ms(frames: u32, sample_rate_hz: u32) -> f64 {
    if sample_rate_hz == 0 {
        0.0
    } else {
        (f64::from(frames) * MILLIS_PER_SECOND) / f64::from(sample_rate_hz)
    }
}

/// Computes deterministic hardware input, output, and round-trip latency in frames.
///
/// - Output latency models `period_frames * nperiods.max(1) + calibrated_out`.
/// - Input latency models `period_frames + calibrated_in` when [`HwDuplexMode::FullDuplex`],
///   or `0` when [`HwDuplexMode::OutputOnly`].
/// - All arithmetic saturates cleanly without integer overflow.
#[inline]
#[must_use]
pub const fn compute_hw_latency_estimate(
    period_frames: u32,
    nperiods: u32,
    duplex_mode: HwDuplexMode,
    calibrated_in: u32,
    calibrated_out: u32,
) -> HwLatencyEstimate {
    let safe_period = if period_frames == 0 { 1 } else { period_frames };
    let safe_nperiods = if nperiods == 0 { 1 } else { nperiods };
    let output_frames = safe_period
        .saturating_mul(safe_nperiods)
        .saturating_add(calibrated_out);
    let input_frames = match duplex_mode {
        HwDuplexMode::OutputOnly => 0,
        HwDuplexMode::FullDuplex => safe_period.saturating_add(calibrated_in),
    };
    let roundtrip_frames = input_frames.saturating_add(output_frames);
    HwLatencyEstimate {
        input_frames,
        output_frames,
        roundtrip_frames,
    }
}

/// Computes [`HwLatencyEstimate`] directly from an [`HwOptions`] configuration.
#[inline]
#[must_use]
pub const fn compute_hw_latency_estimate_from_options(options: &HwOptions) -> HwLatencyEstimate {
    compute_hw_latency_estimate(
        options.period_frames,
        options.nperiods,
        options.duplex_mode,
        options.calibrated_input_latency_frames,
        options.calibrated_output_latency_frames,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latency_estimate_full_duplex_and_output_only() {
        let duplex = compute_hw_latency_estimate(128, 2, HwDuplexMode::FullDuplex, 11, 17);
        assert_eq!(duplex.input_frames, 139);
        assert_eq!(duplex.output_frames, 273);
        assert_eq!(duplex.roundtrip_frames, 412);

        let out_only = compute_hw_latency_estimate(128, 2, HwDuplexMode::OutputOnly, 11, 17);
        assert_eq!(out_only.input_frames, 0);
        assert_eq!(out_only.output_frames, 273);
        assert_eq!(out_only.roundtrip_frames, 273);
    }

    #[test]
    fn latency_estimate_clamps_zero_period_and_converts_ms() {
        let est = compute_hw_latency_estimate(0, 0, HwDuplexMode::FullDuplex, 0, 0);
        assert_eq!(est.input_frames, 1);
        assert_eq!(est.output_frames, 1);
        assert_eq!(est.roundtrip_frames, 2);

        let est48 = compute_hw_latency_estimate(240, 2, HwDuplexMode::FullDuplex, 0, 0);
        assert!((est48.input_ms(48_000) - 5.0).abs() < 1e-9);
        assert!((est48.output_ms(48_000) - 10.0).abs() < 1e-9);
        assert!((est48.roundtrip_ms(48_000) - 15.0).abs() < 1e-9);
        assert_eq!(est48.roundtrip_ms(0), 0.0);
    }
}
