//! 3-band complementary zero-phase multi-resolution STFT crossover (`no_std + alloc`).
//!
//! Combines three time-aligned split-real STFT + centered 3-way HPSS + PGHI engines:
//! - **Low band** (`4096` @ 44.1/48 kHz = `85.3 ms`, `11.7 Hz` bins): bass & vocal fundamentals.
//! - **Mid band** (`1024` @ 44.1/48 kHz = `21.3 ms`, `46.9 Hz` bins): formants, keys, guitars.
//! - **High band** (`512` @ 44.1/48 kHz = `10.7 ms`, `93.8 Hz` bins): attacks, plosives, air.
//!
//! Each crossover uses complementary `cos²` / `sin²` transitions summing to exact `1.0` for
//! coherent tonal/percussive content, while precomputing `sqrt(gain)` (`cos` / `sin`) so
//! incoherent HPSS noise sums at exact `0.0 dB` constant power across both crossover points.

use alloc::vec::Vec;
use core::f32::consts::FRAC_PI_2;

use super::{
    hpss::resolve_hpss_stride,
    offline::{
        OfflineStretchConfig, SR_TIER_2048_MIN_HZ, SR_TIER_4096_MIN_HZ, SR_TIER_8192_MIN_HZ,
        SingleBandJob, stretch_single_stft_band,
    },
    rfft::{
        RealFft256, RealFft512, RealFft1024, RealFft2048, RealFft4096, RealFft8192, RealFftSpec,
    },
};

const DEFAULT_LOW_MID_START_HZ: f32 = 480.0;
const DEFAULT_LOW_MID_END_HZ: f32 = 920.0;
const DEFAULT_MID_HIGH_START_HZ: f32 = 2_400.0;
const DEFAULT_MID_HIGH_END_HZ: f32 = 4_000.0;
const MASK_ACTIVE_EPS: f32 = 1.0e-6;
/// Guard halo (in bins) kept active around the passband for PGHI/HPSS continuity at crossovers.
const CROSSOVER_CONTEXT_HALO_BINS: usize = 16;

/// Identifies one of the three complementary multi-resolution frequency bands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandRole {
    /// Long-window low-frequency band (bass, kick fundamentals, vocal F0).
    Low,
    /// Medium-window mid-frequency band (vocal formants, instruments).
    Mid,
    /// Short-window high-frequency band (transients, plosives, hi-hats, air).
    High,
}

/// Resolved crossover transition edges (in Hz) guaranteed strictly ordered below Nyquist.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrossoverConfig {
    /// Start of the Low → Mid raised-cosine crossover (Hz).
    pub low_mid_start_hz: f32,
    /// End of the Low → Mid raised-cosine crossover (Hz).
    pub low_mid_end_hz: f32,
    /// Start of the Mid → High raised-cosine crossover (Hz).
    pub mid_high_start_hz: f32,
    /// End of the Mid → High raised-cosine crossover (Hz).
    pub mid_high_end_hz: f32,
}

impl CrossoverConfig {
    /// Returns the canonical 3-band crossover bounds safely scaled for `sample_rate_hz`.
    #[must_use]
    pub fn for_sample_rate(sample_rate_hz: u32) -> Self {
        let nyq = (sample_rate_hz as f32) * 0.5;
        let lm_lo = DEFAULT_LOW_MID_START_HZ.min(nyq * 0.14);
        let lm_hi = DEFAULT_LOW_MID_END_HZ.min(nyq * 0.28).max(lm_lo + 1.0);
        let mh_lo = DEFAULT_MID_HIGH_START_HZ.min(nyq * 0.56).max(lm_hi + 1.0);
        let mh_hi = DEFAULT_MID_HIGH_END_HZ.min(nyq * 0.84).max(mh_lo + 1.0);
        Self {
            low_mid_start_hz: lm_lo,
            low_mid_end_hz: lm_hi,
            mid_high_start_hz: mh_lo,
            mid_high_end_hz: mh_hi,
        }
    }

    /// Evaluates the exact raised-cosine (`cos²` / `sin²`) complementary band gain at `freq_hz`.
    ///
    /// For every finite `freq_hz >= 0.0`, `gain(Low, f) + gain(Mid, f) + gain(High, f) == 1.0`.
    #[must_use]
    pub fn gain(&self, role: BandRole, freq_hz: f32) -> f32 {
        let low = if freq_hz <= self.low_mid_start_hz {
            1.0
        } else if freq_hz >= self.low_mid_end_hz {
            0.0
        } else {
            let t =
                (freq_hz - self.low_mid_start_hz) / (self.low_mid_end_hz - self.low_mid_start_hz);
            let c = libm::cosf(t * FRAC_PI_2);
            c * c
        };
        let high = if freq_hz <= self.mid_high_start_hz {
            0.0
        } else if freq_hz >= self.mid_high_end_hz {
            1.0
        } else {
            let t = (freq_hz - self.mid_high_start_hz)
                / (self.mid_high_end_hz - self.mid_high_start_hz);
            let s = libm::sinf(t * FRAC_PI_2);
            s * s
        };
        match role {
            BandRole::Low => low,
            BandRole::High => high,
            BandRole::Mid => (1.0 - low - high).max(0.0),
        }
    }
}

/// Precomputed per-bin crossover gain table and active/context index bounds for one STFT band.
#[derive(Debug, Clone)]
pub(crate) struct BandPassMask {
    pub(crate) gains: Vec<f32>,
    pub(crate) sqrt_gains: Vec<f32>,
    pub(crate) active_lo: usize,
    pub(crate) active_hi: usize,
    pub(crate) ctx_lo: usize,
    pub(crate) ctx_hi: usize,
}

impl BandPassMask {
    #[must_use]
    pub(crate) fn build(
        fft_size: usize,
        sample_rate_hz: u32,
        role: BandRole,
        crossover: CrossoverConfig,
    ) -> Self {
        let half = fft_size / 2;
        let bins = half + 1;
        let bin_hz = (sample_rate_hz as f32) / (fft_size as f32);
        let mut gains = Vec::with_capacity(bins);
        let mut sqrt_gains = Vec::with_capacity(bins);
        let mut active_lo = bins;
        let mut active_hi = 0_usize;
        for k in 0..bins {
            let g = crossover.gain(role, (k as f32) * bin_hz);
            let clean = if g > MASK_ACTIVE_EPS { g } else { 0.0 };
            if clean > 0.0 {
                if active_lo == bins {
                    active_lo = k;
                }
                active_hi = k;
            }
            gains.push(clean);
            sqrt_gains.push(libm::sqrtf(clean));
        }
        if active_lo == bins {
            active_lo = 0;
            active_hi = 0;
        }
        let ctx_lo = active_lo.saturating_sub(CROSSOVER_CONTEXT_HALO_BINS);
        let ctx_hi = (active_hi + CROSSOVER_CONTEXT_HALO_BINS).min(half);
        Self {
            gains,
            sqrt_gains,
            active_lo,
            active_hi,
            ctx_lo,
            ctx_hi,
        }
    }
}

/// Parameters describing a one-shot 3-band multi-resolution HPSS + PGHI stretch job.
pub(crate) struct MultiResJob<'a> {
    pub(crate) input: &'a [f32],
    pub(crate) sample_rate_hz: u32,
    pub(crate) channels: usize,
    pub(crate) in_frames: usize,
    pub(crate) target_frames: usize,
    pub(crate) ref_speed: f64,
    pub(crate) config: OfflineStretchConfig,
}

fn stretch_triplet<L, M, H, G>(job: &MultiResJob<'_>, speed_at_norm: &mut G) -> Vec<f32>
where
    L: RealFftSpec,
    M: RealFftSpec,
    H: RealFftSpec,
    G: FnMut(f64) -> f64,
{
    let xover = CrossoverConfig::for_sample_rate(job.sample_rate_hz);
    let low_mask = BandPassMask::build(L::SIZE, job.sample_rate_hz, BandRole::Low, xover);
    let mid_mask = BandPassMask::build(M::SIZE, job.sample_rate_hz, BandRole::Mid, xover);
    let high_mask = BandPassMask::build(H::SIZE, job.sample_rate_hz, BandRole::High, xover);
    let base = |band_mask, fft_size| SingleBandJob {
        input: job.input,
        channels: job.channels,
        in_frames: job.in_frames,
        target_frames: job.target_frames,
        config: job.config,
        band_mask: Some(band_mask),
        hpss_stride: Some(resolve_hpss_stride(job.ref_speed, fft_size)),
    };

    let mut out = stretch_single_stft_band::<L, _>(base(low_mask, L::SIZE), &mut *speed_at_norm);
    let mid = stretch_single_stft_band::<M, _>(base(mid_mask, M::SIZE), &mut *speed_at_norm);
    let high = stretch_single_stft_band::<H, _>(base(high_mask, H::SIZE), &mut *speed_at_norm);
    for ((dst, &m), &h) in out.iter_mut().zip(mid.iter()).zip(high.iter()) {
        *dst += m + h;
    }
    out
}

/// Runs sample-rate-scaled 3-band complementary multi-resolution HPSS + PGHI time-stretching.
pub(crate) fn stretch_multires_hpss_f32<G>(job: &MultiResJob<'_>, mut speed_at_norm: G) -> Vec<f32>
where
    G: FnMut(f64) -> f64,
{
    if job.sample_rate_hz >= SR_TIER_8192_MIN_HZ {
        stretch_triplet::<RealFft8192, RealFft4096, RealFft2048, _>(job, &mut speed_at_norm)
    } else if job.sample_rate_hz >= SR_TIER_4096_MIN_HZ {
        stretch_triplet::<RealFft8192, RealFft2048, RealFft1024, _>(job, &mut speed_at_norm)
    } else if job.sample_rate_hz >= SR_TIER_2048_MIN_HZ {
        stretch_triplet::<RealFft4096, RealFft1024, RealFft512, _>(job, &mut speed_at_norm)
    } else {
        stretch_triplet::<RealFft2048, RealFft512, RealFft256, _>(job, &mut speed_at_norm)
    }
}
