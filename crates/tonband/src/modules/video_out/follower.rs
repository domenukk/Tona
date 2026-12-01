//! Sample-rate-invariant per-stem 3-band energy and envelope follower state for [`super::VideoOutNode`].

use super::StemVisualFeatures;

/// Internal per-stem filter and envelope state (stack-allocated, zero heap usage).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct StemFollowerState {
    lp_sub: f32,
    lp_mid: f32,
    fast_env: f32,
    slow_env: f32,
    prev_energy: f32,
    sum_sq: f32,
    peak: f32,
    sub_sq: f32,
    mid_sq: f32,
    high_sq: f32,
    sample_count: u32,
}

/// Sample-rate-invariant filter and envelope coefficients for [`StemFollowerState::push_sample`].
#[derive(Clone, Copy, Debug)]
pub(super) struct StemFollowerCoeffs {
    alpha_sub: f32,
    alpha_mid: f32,
    fast_attack: f32,
    fast_release: f32,
    slow_env: f32,
}

impl StemFollowerCoeffs {
    /// Time constants matching the original `44.1 kHz` visual detector (`0.08`, `0.0015`, `0.0004`).
    const FAST_ATTACK_TAU_SECS: f32 = 0.000_272;
    const FAST_RELEASE_TAU_SECS: f32 = 0.015_1;
    const SLOW_ENV_TAU_SECS: f32 = 0.056_7;
    const SUB_CUTOFF_HZ: f32 = 120.0;
    const MID_CUTOFF_HZ: f32 = 2500.0;

    #[inline]
    pub(super) fn for_sample_rate(sample_rate_hz: f32) -> Self {
        let sr = sample_rate_hz.max(1.0);
        Self {
            alpha_sub: (core::f32::consts::TAU * Self::SUB_CUTOFF_HZ / sr).clamp(0.001, 0.99),
            alpha_mid: (core::f32::consts::TAU * Self::MID_CUTOFF_HZ / sr).clamp(0.005, 0.99),
            fast_attack: (1.0 - libm::expf(-1.0 / (Self::FAST_ATTACK_TAU_SECS * sr)))
                .clamp(1e-5, 1.0),
            fast_release: (1.0 - libm::expf(-1.0 / (Self::FAST_RELEASE_TAU_SECS * sr)))
                .clamp(1e-6, 1.0),
            slow_env: (1.0 - libm::expf(-1.0 / (Self::SLOW_ENV_TAU_SECS * sr))).clamp(1e-6, 1.0),
        }
    }
}

impl StemFollowerState {
    const RESIDUAL_ENVELOPE_FLOOR: f32 = 1.0e-6;

    #[inline]
    #[must_use]
    pub(super) fn has_residual_envelope(&self) -> bool {
        self.fast_env > Self::RESIDUAL_ENVELOPE_FLOOR
            || self.slow_env > Self::RESIDUAL_ENVELOPE_FLOOR
    }

    #[inline]
    pub(super) fn advance_silence(&mut self, samples: usize, coeffs: StemFollowerCoeffs) {
        if samples == 0 || !self.has_residual_envelope() {
            return;
        }
        let n = samples as i32;
        let fast_rem = libm::powf((1.0 - coeffs.fast_release).clamp(0.0, 1.0), n as f32);
        let slow_rem = libm::powf((1.0 - coeffs.slow_env).clamp(0.0, 1.0), n as f32);
        self.fast_env *= fast_rem;
        self.slow_env *= slow_rem;
        if self.fast_env <= Self::RESIDUAL_ENVELOPE_FLOOR {
            self.fast_env = 0.0;
        }
        if self.slow_env <= Self::RESIDUAL_ENVELOPE_FLOOR {
            self.slow_env = 0.0;
        }
        self.lp_sub = 0.0;
        self.lp_mid = 0.0;
    }

    #[inline]
    pub(super) fn push_sample(&mut self, sample: f32, coeffs: StemFollowerCoeffs) {
        let abs_s = sample.abs();
        if abs_s > self.peak {
            self.peak = abs_s;
        }
        self.sum_sq += sample * sample;

        // 1-pole cascade for 3-band energy estimation (sub < 120Hz, mid 120..2500Hz, high > 2500Hz)
        self.lp_sub += coeffs.alpha_sub * (sample - self.lp_sub);
        self.lp_mid += coeffs.alpha_mid * (sample - self.lp_mid);
        let sub = self.lp_sub;
        let mid = self.lp_mid - sub;
        let high = sample - self.lp_mid;

        self.sub_sq += sub * sub;
        self.mid_sq += mid * mid;
        self.high_sq += high * high;

        // Sample-rate-invariant fast attack / exponential release and slow baseline envelopes
        let fast_coeff = if abs_s > self.fast_env {
            coeffs.fast_attack
        } else {
            coeffs.fast_release
        };
        self.fast_env += fast_coeff * (abs_s - self.fast_env);
        self.slow_env += coeffs.slow_env * (abs_s - self.slow_env);
        self.sample_count += 1;
    }

    #[inline]
    pub(super) fn snapshot_and_reset(&mut self) -> StemVisualFeatures {
        let inv_n = if self.sample_count > 0 {
            1.0 / (self.sample_count as f32)
        } else {
            0.0
        };
        let rms = libm::sqrtf(self.sum_sq * inv_n);
        let sub_rms = libm::sqrtf(self.sub_sq * inv_n);
        let mid_rms = libm::sqrtf(self.mid_sq * inv_n);
        let high_rms = libm::sqrtf(self.high_sq * inv_n);
        let total_band = (sub_rms + mid_rms + high_rms).max(1e-6);
        let centroid_norm = ((mid_rms * 0.35 + high_rms * 1.0) / total_band).clamp(0.0, 1.0);
        let flux = (rms - self.prev_energy).max(0.0) * 4.0;
        self.prev_energy = rms;

        let out = StemVisualFeatures {
            rms,
            peak: self.peak,
            envelope: 0.70 * self.fast_env + 0.30 * self.slow_env,
            spectral_flux: flux,
            spectral_centroid_norm: centroid_norm,
            sub_energy: sub_rms,
            mid_energy: mid_rms,
            high_energy: high_rms,
        };

        self.sum_sq = 0.0;
        self.peak = 0.0;
        self.sub_sq = 0.0;
        self.mid_sq = 0.0;
        self.high_sq = 0.0;
        self.sample_count = 0;
        out
    }
}
