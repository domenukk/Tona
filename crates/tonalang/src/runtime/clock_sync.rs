//! Continuous NTP-Style RTT Clock-Offset Estimator and Sub-Sample Audio PLL Drift Compensation (`Track P.3`).

use serde::{Deserialize, Serialize};

/// Window capacity for [`ClockSyncFilter`] (`8` recent `TimingSync` exchanges).
pub const CLOCK_SYNC_WINDOW_LEN: usize = 8;

/// Maximum proportional-integral playback rate nudge (`±0.05%` = `±0.0005`, `<= 0.86` cents, pitch-imperceptible).
pub const MAX_AUDIO_PLL_RATE_DELTA: f64 = 0.0005;

/// A single four-timestamp NTP-style `TimingSync` ping/pong exchange in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClockSyncSample {
    /// Client transmit timestamp (`t1`) in milliseconds.
    pub client_tx_ms: f64,
    /// Server receive timestamp (`t2`) in milliseconds.
    pub server_rx_ms: f64,
    /// Server transmit timestamp (`t3`) in milliseconds.
    pub server_tx_ms: f64,
    /// Client receive timestamp (`t4`) in milliseconds.
    pub client_rx_ms: f64,
}

impl ClockSyncSample {
    /// Round-trip network delay `(t4 - t1) - (t3 - t2)` in milliseconds.
    #[inline]
    #[must_use]
    pub const fn rtt_ms(self) -> f64 {
        ((self.client_rx_ms - self.client_tx_ms) - (self.server_tx_ms - self.server_rx_ms)).max(0.0)
    }

    /// Estimated clock offset `((t2 - t1) + (t3 - t4)) / 2` (`server_time - client_time`) in milliseconds.
    #[inline]
    #[must_use]
    pub const fn clock_offset_ms(self) -> f64 {
        f64::midpoint(
            self.server_rx_ms - self.client_tx_ms,
            self.server_tx_ms - self.client_rx_ms,
        )
    }
}

/// Windowed lowest-RTT quartile clock-offset estimator (`Track P.3`).
///
/// Rejects asymmetric cellular packet delay variation (PDV) spikes by sorting the last
/// [`CLOCK_SYNC_WINDOW_LEN`] samples by round-trip time and averaging the clock offsets
/// of the lowest-RTT quartile.
#[derive(Debug, Clone)]
pub struct ClockSyncFilter {
    samples: [ClockSyncSample; CLOCK_SYNC_WINDOW_LEN],
    len: usize,
    write_idx: usize,
}

impl Default for ClockSyncFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl ClockSyncFilter {
    /// Creates an empty [`ClockSyncFilter`].
    #[must_use]
    pub const fn new() -> Self {
        let zero = ClockSyncSample {
            client_tx_ms: 0.0,
            server_rx_ms: 0.0,
            server_tx_ms: 0.0,
            client_rx_ms: 0.0,
        };
        Self {
            samples: [zero; CLOCK_SYNC_WINDOW_LEN],
            len: 0,
            write_idx: 0,
        }
    }

    /// Pushes a new 4-timestamp [`ClockSyncSample`] and returns `(estimated_offset_ms, min_rtt_ms)`.
    pub fn push_sample(&mut self, sample: ClockSyncSample) -> (f64, f64) {
        self.samples[self.write_idx] = sample;
        self.write_idx = (self.write_idx + 1) % CLOCK_SYNC_WINDOW_LEN;
        if self.len < CLOCK_SYNC_WINDOW_LEN {
            self.len += 1;
        }
        (self.estimated_offset_ms(), self.min_rtt_ms())
    }

    /// Returns the estimated `server - client` clock offset in milliseconds using the lowest-RTT quartile.
    #[must_use]
    pub fn estimated_offset_ms(&self) -> f64 {
        if self.len == 0 {
            return 0.0;
        }
        let mut pairs = [(0.0_f64, 0.0_f64); CLOCK_SYNC_WINDOW_LEN];
        for (dst, s) in pairs.iter_mut().zip(self.samples[..self.len].iter()) {
            *dst = (s.rtt_ms(), s.clock_offset_ms());
        }
        let active = &mut pairs[..self.len];
        active.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal));

        let quartile_count = (self.len / 4).max(1);
        let sum: f64 = active[..quartile_count].iter().map(|(_, off)| *off).sum();
        sum / (quartile_count as f64)
    }

    /// Returns the minimum observed round-trip time in the current window in milliseconds.
    #[must_use]
    pub fn min_rtt_ms(&self) -> f64 {
        if self.len == 0 {
            return 0.0;
        }
        self.samples[..self.len]
            .iter()
            .map(|s| s.rtt_ms())
            .fold(f64::INFINITY, f64::min)
    }
}

/// Proportional-Integral (PI) Audio Phase-Locked Loop controller (`Track P.3`).
///
/// Smoothly nudges the effective playback rate within `±0.05%` (`<= 0.86` cents) to compensate
/// for hardware crystal oscillator drift (`±20..50 ppm`) without sample drops or click transients.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AudioPllController {
    /// Proportional gain (rate delta per millisecond of phase error).
    pub kp: f64,
    /// Integral gain (rate delta per millisecond-second of accumulated phase error).
    pub ki: f64,
    /// Accumulated integral term (clamped to `±MAX_AUDIO_PLL_RATE_DELTA`).
    pub integral: f64,
    /// Current playback rate ratio (`1.0` = nominal, clamped to `[0.9995, 1.0005]`).
    pub current_rate_ratio: f64,
}

impl Default for AudioPllController {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioPllController {
    /// Creates a calibrated [`AudioPllController`] with `kp = 0.00025` and `ki = 0.00008`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            kp: 0.00025,
            ki: 0.00008,
            integral: 0.0,
            current_rate_ratio: 1.0,
        }
    }

    /// Updates the PI loop given `phase_error_ms` (`target_time_ms - local_time_ms`) over `dt_sec`
    /// and returns the clamped playback rate multiplier in `[1.0 - 0.0005, 1.0 + 0.0005]`.
    pub fn update(&mut self, phase_error_ms: f64, dt_sec: f64) -> f64 {
        let dt = dt_sec.max(0.0);
        self.integral = (self.integral + self.ki * phase_error_ms * dt)
            .clamp(-MAX_AUDIO_PLL_RATE_DELTA, MAX_AUDIO_PLL_RATE_DELTA);
        let p_term = self.kp * phase_error_ms;
        let delta =
            (p_term + self.integral).clamp(-MAX_AUDIO_PLL_RATE_DELTA, MAX_AUDIO_PLL_RATE_DELTA);
        self.current_rate_ratio = 1.0 + delta;
        self.current_rate_ratio
    }

    /// Resets the PLL integrator and rate ratio to nominal `1.0`.
    /// Returns the active playback rate ratio (`1.0` = nominal).
    #[inline]
    #[must_use]
    pub const fn rate_ratio(&self) -> f64 {
        self.current_rate_ratio
    }

    pub const fn reset(&mut self) {
        self.integral = 0.0;
        self.current_rate_ratio = 1.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clock_sync_filter_rejects_cellular_jitter_spikes() {
        let true_offset_ms = 42.5_f64;
        let base_one_way_ms = 50.0_f64; // 100 ms baseline RTT
        let mut filter = ClockSyncFilter::new();

        // Feed 16 simulated TimingSync exchanges where every 3rd packet suffers a 450 ms
        // asymmetric cellular uplink or downlink PDV spike.
        for i in 0..16 {
            let client_tx = (i as f64) * 250.0;
            let (uplink_jitter, downlink_jitter) = match i % 4 {
                1 => (450.0, 4.0), // Severe uplink congestion spike
                3 => (3.0, 450.0), // Severe downlink bufferbloat spike
                _ => ((i as f64 % 3.0) * 1.2, ((i + 1) as f64 % 2.0) * 1.5), // Nominal < 3 ms jitter
            };
            let server_rx = client_tx + true_offset_ms + base_one_way_ms + uplink_jitter;
            let server_tx = server_rx + 0.5;
            let client_rx = server_tx - true_offset_ms + base_one_way_ms + downlink_jitter;

            let est = filter.push_sample(ClockSyncSample {
                client_tx_ms: client_tx,
                server_rx_ms: server_rx,
                server_tx_ms: server_tx,
                client_rx_ms: client_rx,
            });
            assert!(est.0.is_finite() && est.1.is_finite());
        }

        let estimated = filter.estimated_offset_ms();
        let err = (estimated - true_offset_ms).abs();
        assert!(
            err <= 3.0,
            "Estimated clock offset ({estimated:.2} ms) must stay within ±3.0 ms of true offset ({true_offset_ms:.2} ms), err={err:.2} ms"
        );
    }

    #[test]
    fn test_audio_pll_corrects_50ppm_clock_drift_click_free() {
        // Simulate 60 seconds of playback between a reference master clock and a local mobile
        // crystal oscillator skewed by +50 ppm (+0.000050 relative drift = 3.0 ms/min).
        let crystal_skew = -0.000_050_f64; // Local clock runs 50 ppm slow without PLL
        let dt_sec = 0.010_f64; // 10 ms control block (~441 samples)
        let steps = (60.0 / dt_sec) as usize;

        let mut pll = AudioPllController::new();
        let mut master_time_ms = 0.0_f64;
        let mut local_time_ms = 0.0_f64;
        let mut prev_sample = 0.0_f64;
        let mut phase_rad = 0.0_f64;
        let freq_hz = 220.0_f64;
        let sample_rate = 48_000.0_f64;
        let mut max_sample_step = 0.0_f64;

        for step in 0..steps {
            let phase_error_ms = master_time_ms - local_time_ms;
            let rate_ratio = pll.update(phase_error_ms, dt_sec);
            master_time_ms += dt_sec * 1000.0;

            // Assert rate nudge stays strictly within ±0.05% (pitch-imperceptible)
            assert!(
                (rate_ratio - 1.0).abs() <= MAX_AUDIO_PLL_RATE_DELTA + 1e-12,
                "PLL rate ratio ({rate_ratio}) exceeded ±0.05% bound"
            );

            // Advance local audio clock with crystal skew compensated by PLL rate_ratio
            let effective_rate = (1.0 + crystal_skew) * rate_ratio;
            local_time_ms += dt_sec * 1000.0 * effective_rate;

            // Render 48 frames at 48 kHz and verify click-free waveform continuity
            for _ in 0..48 {
                phase_rad += core::f64::consts::TAU * freq_hz * effective_rate / sample_rate;
                let sample = phase_rad.sin();
                if step > 0 {
                    let jump = (sample - prev_sample).abs();
                    if jump > max_sample_step {
                        max_sample_step = jump;
                    }
                }
                prev_sample = sample;
            }
        }

        let final_phase_err_ms = (master_time_ms - local_time_ms).abs();
        assert!(
            final_phase_err_ms < 0.5,
            "60s phase error under 50 ppm drift must stay < 0.5 ms (got {final_phase_err_ms:.4} ms)"
        );
        assert!(
            max_sample_step < 0.05,
            "PLL rate modulation must be click-free (max sample jump = {max_sample_step:.5})"
        );

        // Also verify two live AudioRuntime instances rendering audio with a 50 ppm sample-rate skew
        // stay phase-locked within < 0.5 ms with zero sample discontinuities.
        let compiled = crate::compile(
            "bpm: 120\nlead = Saw(cutoff: 1200hz)\n#main 4bars {\n    lead [C4 E4 G4 B4]\n}\n",
        );
        let graph = compiled.graph.expect("compiled graph");
        let mut master_rt = crate::runtime::AudioRuntime::new(48_000.0);
        // Follower hardware crystal runs 50 ppm slow (48,002.4 Hz nominal divisor vs 48,000 Hz)
        let mut follower_rt = crate::runtime::AudioRuntime::new(48_000.0 * (1.0 + 50e-6));
        master_rt.load_graph(graph.clone(), false);
        follower_rt.load_graph(graph, false);
        master_rt.play();
        follower_rt.play();

        let block_frames = 4_800usize; // 100 ms blocks
        let mut prev_sample = 0.0_f32;
        let mut max_audio_jump = 0.0_f32;
        for step in 0..600 {
            let (ml, _) = master_rt.process_block(block_frames);
            assert_eq!(ml.len(), block_frames);
            let (fl_l, _) = follower_rt.process_block(block_frames);
            if step > 0 {
                for &s in &fl_l {
                    let jump = (s - prev_sample).abs();
                    if jump > max_audio_jump {
                        max_audio_jump = jump;
                    }
                    prev_sample = s;
                }
            } else if let Some(&last) = fl_l.last() {
                prev_sample = last;
            }
            let pll_ratio = follower_rt.sync_pll_to_master_beat(master_rt.current_beat, 0.0, 0.1);
            assert!(pll_ratio.is_finite());
        }
        let beats_per_sec = master_rt.bpm / 60.0;
        let final_beat_err = master_rt.current_beat - follower_rt.current_beat;
        let final_rt_err_ms = (final_beat_err / beats_per_sec).abs() * 1000.0;
        assert!(
            final_rt_err_ms < 0.5,
            "Expected AudioRuntime PLL phase error < 0.5 ms after 60s of 50ppm skew, got {final_rt_err_ms:.4} ms"
        );
        assert!(
            max_audio_jump < 0.45,
            "Expected click-free AudioRuntime PLL audio output, max sample jump was {max_audio_jump:.4}"
        );
    }

    #[test]
    fn test_clock_sync_filter_empty_and_single_sample_and_window_wraparound() {
        let mut filter = ClockSyncFilter::new();
        assert_eq!(filter.estimated_offset_ms(), 0.0);
        assert_eq!(filter.min_rtt_ms(), 0.0);

        // Single sample edge case
        let s1 = ClockSyncSample {
            client_tx_ms: 100.0,
            server_rx_ms: 120.0,
            server_tx_ms: 121.0,
            client_rx_ms: 145.0,
        };
        // RTT = (145 - 100) - (121 - 120) = 45 - 1 = 44 ms
        // Offset = ((120 - 100) + (121 - 145)) / 2 = (20 + (-24)) / 2 = -2.0 ms
        let (est_off, min_rtt) = filter.push_sample(s1);
        assert!((est_off - (-2.0)).abs() < 1e-6);
        assert!((min_rtt - 44.0).abs() < 1e-6);
        assert_eq!(filter.len, 1);

        // Fill window with 12 samples (capacity is CLOCK_SYNC_WINDOW_LEN = 8)
        for i in 2..=12 {
            let offset_f = i as f64;
            let sample = ClockSyncSample {
                client_tx_ms: 100.0 * offset_f,
                server_rx_ms: 100.0 * offset_f + 10.0,
                server_tx_ms: 100.0 * offset_f + 11.0,
                client_rx_ms: 100.0 * offset_f + 25.0,
            };
            filter.push_sample(sample);
        }
        assert_eq!(filter.len, CLOCK_SYNC_WINDOW_LEN);

        // Degenerate timestamp where client_rx < client_tx (clock stepped backwards)
        let degenerate = ClockSyncSample {
            client_tx_ms: 500.0,
            server_rx_ms: 400.0,
            server_tx_ms: 400.0,
            client_rx_ms: 450.0,
        };
        assert_eq!(degenerate.rtt_ms(), 0.0);
    }

    #[test]
    fn test_audio_pll_anti_windup_and_clamp_boundaries() {
        let mut pll = AudioPllController::new();
        assert_eq!(pll.rate_ratio(), 1.0);

        // Zero dt_sec must not panic or cause NaN
        let ratio_zero_dt = pll.update(50.0, 0.0);
        assert!(ratio_zero_dt.is_finite());

        // Huge positive phase error (+10,000 ms) must clamp strictly at maximum speedup
        let max_speedup = pll.update(10_000.0, 0.1);
        assert!((max_speedup - (1.0 + MAX_AUDIO_PLL_RATE_DELTA)).abs() < 1e-12);

        // Huge negative phase error (-10,000 ms) must clamp strictly at maximum slowdown
        let max_slowdown = pll.update(-10_000.0, 0.1);
        assert!((max_slowdown - (1.0 - MAX_AUDIO_PLL_RATE_DELTA)).abs() < 1e-12);

        // Reset clears accumulated integrator and restores rate ratio to exactly 1.0
        pll.reset();
        assert_eq!(pll.rate_ratio(), 1.0);
    }
}
