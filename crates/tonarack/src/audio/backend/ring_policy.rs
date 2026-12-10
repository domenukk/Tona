//! Platform-independent adaptive ring-buffer lead policy for real-time `WebAudio` worklet streaming.
//!
//! Shared between the `wasm32` `AudioWorklet` backend and native host unit tests so lead-time
//! expansion on transient browser stalls (e.g., mobile GPU pinch-zoom, canvas drags, or shader
//! compile spikes) and steady-state relaxation are verified identically across architectures.

/// Lock-free stereo ring buffer capacity in frames (`32768` frames ≈ 682.7 ms at 48 kHz; power of 2).
pub const WASM_AUDIO_RING_FRAMES: usize = 32_768;
/// Fixed DSP render quantum on desktop and mobile Web Workers (`256` frames ≈ 5.3 ms at 48 kHz).
pub const WASM_PRODUCER_CHUNK_FRAMES: u32 = 256;
/// Fixed DSP render quantum on main-thread fallback (`512` frames ≈ 10.7 ms at 48 kHz).
pub const WASM_FALLBACK_PRODUCER_CHUNK_FRAMES: u32 = 512;
/// Steady ring lead on desktop with a dedicated Web Worker (`2048` frames ≈ 42.7 ms at 48 kHz).
pub const DESKTOP_BASE_LEAD_FRAMES: u32 = 2048;
/// Maximum adaptive ring lead on desktop with a dedicated Web Worker (`16384` frames ≈ 341.3 ms).
pub const DESKTOP_MAX_LEAD_FRAMES: u32 = 16_384;
/// Steady ring lead on mobile touch devices with a dedicated Web Worker (`6144` frames ≈ 128.0 ms).
pub const MOBILE_BASE_LEAD_FRAMES: u32 = 6144;
/// Maximum adaptive ring lead on mobile touch devices (`20480` frames ≈ 426.7 ms).
pub const MOBILE_MAX_LEAD_FRAMES: u32 = 20_480;
/// Steady ring lead when running without Web Workers (`4096` frames ≈ 85.3 ms at 48 kHz).
pub const FALLBACK_BASE_LEAD_FRAMES: u32 = 4096;
/// Maximum adaptive ring lead for the main-thread fallback timer (`16384` frames ≈ 341.3 ms).
pub const FALLBACK_MAX_LEAD_FRAMES: u32 = 16_384;
/// Initial startup pre-fill lead on desktop (`6144` frames ≈ 128.0 ms) absorbing `DevTools` attach.
pub const DESKTOP_STARTUP_LEAD_FRAMES: u32 = 6144;
/// Initial startup pre-fill lead on mobile touch devices (`8192` frames ≈ 170.7 ms).
pub const MOBILE_STARTUP_LEAD_FRAMES: u32 = 8192;
/// Initial startup pre-fill lead on main-thread fallback (`6144` frames ≈ 128.0 ms).
pub const FALLBACK_STARTUP_LEAD_FRAMES: u32 = 6144;
/// Cushion added per detected underrun burst (`2048` frames ≈ 42.7 ms at 48 kHz).
pub const ADAPTIVE_LEAD_STEP_UP_FRAMES: u32 = 2048;
/// Gentle lead step-down once sustained clean playback completes (`256` frames ≈ 5.3 ms).
pub const ADAPTIVE_LEAD_STEP_DOWN_FRAMES: u32 = 256;
/// Minimum underrun-free audio frames elapsed before relaxing the ring lead (`8 s` at 48 kHz).
pub const ADAPTIVE_RELAX_HOLD_FRAMES: u64 = 384_000;
/// Minimum prime level required inside `AudioWorkletProcessor` before unmuting the output.
pub const MIN_WORKLET_PRIME_FRAMES: u32 = 512;
/// Maximum prime level required inside `AudioWorkletProcessor` so first-note latency stays tight.
pub const MAX_WORKLET_PRIME_FRAMES: u32 = 3072;
/// Post-underrun re-prime hysteresis cap (`512` frames ≈ `10.7 ms` at 48 kHz = two 256-frame worker
/// chunks) preventing rapid fade-in/fade-out stutter while the producer recovers from a spike.
pub const WORKLET_REPRIME_CAP_FRAMES: u32 = 512;
/// Proactive ring cushion (`4096` frames ≈ `85.3 ms` at 48 kHz) applied when live patching triggers
/// a topology rebuild so newly spawned modules warm up without starving the output ring.
pub const TOPOLOGY_REBUILD_PROACTIVE_LEAD_FRAMES: u32 = 4096;
/// Stereo frames per hardware-scheduled `AudioBuffer` slice (`~21.3 ms` at 48 kHz).
pub const SCHEDULED_SLICE_FRAMES: usize = 1024;
/// Number of pre-allocated stereo `AudioBuffer` slots (`96 × 1024 = 98,304` frames).
pub const SCHEDULED_POOL_SLOTS: usize = 96;
/// Safety margin of unscheduled slots preventing wrap-around overwrite of still-playing buffers.
pub const SCHEDULED_POOL_SAFETY_MARGIN_SLOTS: usize = 8;
/// Upper lookahead cap (`1,650 ms`) absorbing `DevTools` attach & software `WebGL2` resizes.
pub const SCHEDULED_MAX_LOOKAHEAD_SECS: f64 = 1.650;
const FALLBACK_SCHEDULED_SAMPLE_RATE_HZ: f64 = 48_000.0;
const MIN_VALID_SAMPLE_RATE_HZ: f32 = 8_000.0;

/// Computes the maximum safe lookahead duration (seconds) for the scheduled `AudioBuffer` ring
/// pool so high-rate DACs (`88.2 kHz`, `96 kHz`, `192 kHz`) never wrap and overwrite live slots.
#[must_use]
pub fn max_safe_scheduled_lookahead_secs(sample_rate_hz: f32) -> f64 {
    let sr = if sample_rate_hz.is_finite() && sample_rate_hz >= MIN_VALID_SAMPLE_RATE_HZ {
        f64::from(sample_rate_hz)
    } else {
        FALLBACK_SCHEDULED_SAMPLE_RATE_HZ
    };
    let usable_slots = SCHEDULED_POOL_SLOTS.saturating_sub(SCHEDULED_POOL_SAFETY_MARGIN_SLOTS);
    let pool_safe_secs = (usable_slots as f64) * (SCHEDULED_SLICE_FRAMES as f64) / sr;
    pool_safe_secs.min(SCHEDULED_MAX_LOOKAHEAD_SECS)
}

/// `WebAudio` streaming execution profile determining `AudioContext` `latencyHint` and ring headroom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdaptiveRingProfile {
    DesktopWorker,
    MobileWorker,
    MainThreadFallback,
}

impl AdaptiveRingProfile {
    /// Selects the profile based on dedicated Web Worker availability and touch-screen form factor.
    #[must_use]
    pub const fn select(has_dedicated_worker: bool, is_mobile_touch: bool) -> Self {
        if !has_dedicated_worker {
            Self::MainThreadFallback
        } else if is_mobile_touch {
            Self::MobileWorker
        } else {
            Self::DesktopWorker
        }
    }

    /// Baseline steady-state target ring lead in frames.
    #[must_use]
    pub const fn base_lead_frames(self) -> u32 {
        match self {
            Self::DesktopWorker => DESKTOP_BASE_LEAD_FRAMES,
            Self::MobileWorker => MOBILE_BASE_LEAD_FRAMES,
            Self::MainThreadFallback => FALLBACK_BASE_LEAD_FRAMES,
        }
    }

    /// Upper cap on adaptive ring lead in frames (strictly below `WASM_AUDIO_RING_FRAMES`).
    #[must_use]
    pub const fn max_lead_frames(self) -> u32 {
        match self {
            Self::DesktopWorker => DESKTOP_MAX_LEAD_FRAMES,
            Self::MobileWorker => MOBILE_MAX_LEAD_FRAMES,
            Self::MainThreadFallback => FALLBACK_MAX_LEAD_FRAMES,
        }
    }

    /// Fixed DSP render quantum rendered per producer iteration for this profile.
    #[must_use]
    pub const fn chunk_frames(self) -> usize {
        match self {
            Self::DesktopWorker | Self::MobileWorker => WASM_PRODUCER_CHUNK_FRAMES as usize,
            Self::MainThreadFallback => WASM_FALLBACK_PRODUCER_CHUNK_FRAMES as usize,
        }
    }

    /// Initial startup pre-fill cushion applied when unmuting the worklet to absorb first-beat spikes.
    #[must_use]
    pub const fn startup_lead_frames(self) -> u32 {
        match self {
            Self::DesktopWorker => DESKTOP_STARTUP_LEAD_FRAMES,
            Self::MobileWorker => MOBILE_STARTUP_LEAD_FRAMES,
            Self::MainThreadFallback => FALLBACK_STARTUP_LEAD_FRAMES,
        }
    }

    /// Initial prime threshold passed to `TonaRtRingProcessor` before starting playback.
    #[must_use]
    pub const fn prime_frames(self) -> u32 {
        let half_lead = self.base_lead_frames() / 2;
        if half_lead < MIN_WORKLET_PRIME_FRAMES {
            MIN_WORKLET_PRIME_FRAMES
        } else if half_lead > MAX_WORKLET_PRIME_FRAMES {
            MAX_WORKLET_PRIME_FRAMES
        } else {
            half_lead
        }
    }

    /// Post-underrun re-prime hysteresis threshold preventing fade-in/fade-out chatter.
    #[must_use]
    pub const fn reprime_frames(self) -> u32 {
        let prime = self.prime_frames();
        if prime < WORKLET_REPRIME_CAP_FRAMES {
            prime
        } else {
            WORKLET_REPRIME_CAP_FRAMES
        }
    }

    /// Browser `AudioContextOptions.latencyHint` suited to this profile's scheduling constraints.
    #[must_use]
    pub const fn latency_hint(self) -> &'static str {
        match self {
            Self::DesktopWorker => "interactive",
            Self::MobileWorker | Self::MainThreadFallback => "balanced",
        }
    }
}

/// Outcome of inspecting worklet counters on a producer tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingLeadUpdate {
    Unchanged,
    Expanded {
        previous: u32,
        current: u32,
        underrun_delta: u32,
    },
    Relaxed {
        previous: u32,
        current: u32,
    },
}

/// Stateful hysteresis controller that widens ring buffering immediately on browser thread stalls
/// and gently shrinks back toward baseline after sustained clean playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdaptiveRingLead {
    profile: AdaptiveRingProfile,
    current_lead: u32,
    last_underruns: u32,
    last_read_cursor: u32,
    clean_frames_accum: u64,
}

impl AdaptiveRingLead {
    #[must_use]
    pub const fn new(profile: AdaptiveRingProfile) -> Self {
        Self {
            profile,
            current_lead: profile.base_lead_frames(),
            last_underruns: 0,
            last_read_cursor: 0,
            clean_frames_accum: 0,
        }
    }

    /// Active target lead in frames.
    #[must_use]
    pub const fn target_lead_frames(&self) -> u32 {
        self.current_lead
    }

    /// Active streaming profile.
    #[must_use]
    pub const fn profile(&self) -> AdaptiveRingProfile {
        self.profile
    }

    /// Proactively widens the ring lead to at least `floor_frames` (clamped to `max_lead_frames`)
    /// on browser resize / `DevTools` attach before an underrun occurs, resetting the relax timer.
    pub fn apply_proactive_floor(&mut self, floor_frames: u32) -> bool {
        let target = floor_frames.min(self.profile.max_lead_frames());
        if target > self.current_lead {
            self.current_lead = target;
            self.clean_frames_accum = 0;
            true
        } else {
            false
        }
    }

    /// Advances the controller with the latest monotonic `read_cursor` and `underrun_count`.
    pub fn observe(&mut self, read_cursor: u32, underrun_count: u32) -> RingLeadUpdate {
        let consumed = read_cursor.wrapping_sub(self.last_read_cursor);
        self.last_read_cursor = read_cursor;

        let underrun_delta = underrun_count.wrapping_sub(self.last_underruns);
        if underrun_delta > 0 {
            self.last_underruns = underrun_count;
            self.clean_frames_accum = 0;
            let previous = self.current_lead;
            let boost = underrun_delta
                .min(8)
                .saturating_mul(ADAPTIVE_LEAD_STEP_UP_FRAMES);
            let next = previous
                .saturating_add(boost)
                .min(self.profile.max_lead_frames());
            self.current_lead = next;
            if next != previous {
                return RingLeadUpdate::Expanded {
                    previous,
                    current: next,
                    underrun_delta,
                };
            }
            return RingLeadUpdate::Unchanged;
        }

        let base = self.profile.base_lead_frames();
        if self.current_lead <= base {
            self.clean_frames_accum = 0;
            return RingLeadUpdate::Unchanged;
        }

        self.clean_frames_accum = self.clean_frames_accum.saturating_add(u64::from(consumed));
        if self.clean_frames_accum >= ADAPTIVE_RELAX_HOLD_FRAMES {
            self.clean_frames_accum = 0;
            let previous = self.current_lead;
            let next = previous
                .saturating_sub(ADAPTIVE_LEAD_STEP_DOWN_FRAMES)
                .max(base);
            self.current_lead = next;
            if next != previous {
                return RingLeadUpdate::Relaxed {
                    previous,
                    current: next,
                };
            }
        }
        RingLeadUpdate::Unchanged
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_capacity_is_power_of_two_and_above_all_max_leads() {
        assert!(WASM_AUDIO_RING_FRAMES.is_power_of_two());
        for profile in [
            AdaptiveRingProfile::DesktopWorker,
            AdaptiveRingProfile::MobileWorker,
            AdaptiveRingProfile::MainThreadFallback,
        ] {
            let base = profile.base_lead_frames();
            let max = profile.max_lead_frames();
            let prime = profile.prime_frames();
            let chunk = profile.chunk_frames();
            let startup = profile.startup_lead_frames();
            assert!(base <= max);
            assert!(startup >= base && startup <= max);
            assert!(chunk.is_power_of_two() && chunk <= base as usize);
            assert!((max as usize) + chunk < WASM_AUDIO_RING_FRAMES);
            assert!(prime >= MIN_WORKLET_PRIME_FRAMES);
            assert!(prime <= base);
        }
    }

    #[test]
    fn profile_selection_uses_balanced_latency_on_mobile_and_fallback() {
        assert_eq!(
            AdaptiveRingProfile::select(true, false).latency_hint(),
            "interactive"
        );
        assert_eq!(
            AdaptiveRingProfile::select(true, true).latency_hint(),
            "balanced"
        );
        assert_eq!(
            AdaptiveRingProfile::select(false, false).latency_hint(),
            "balanced"
        );
    }

    #[test]
    fn adaptive_lead_expands_on_underrun_and_relaxes_after_clean_playback() {
        let mut lead = AdaptiveRingLead::new(AdaptiveRingProfile::MobileWorker);
        assert_eq!(lead.target_lead_frames(), MOBILE_BASE_LEAD_FRAMES);

        // Single underrun bumps headroom by +1024 frames.
        let expanded = lead.observe(128, 1);
        assert_eq!(
            expanded,
            RingLeadUpdate::Expanded {
                previous: MOBILE_BASE_LEAD_FRAMES,
                current: MOBILE_BASE_LEAD_FRAMES + ADAPTIVE_LEAD_STEP_UP_FRAMES,
                underrun_delta: 1,
            }
        );

        // Before the hold window completes, headroom remains widened.
        assert_eq!(
            lead.observe(128 + (ADAPTIVE_RELAX_HOLD_FRAMES as u32 / 2), 1),
            RingLeadUpdate::Unchanged
        );

        // Once full clean hold completes, headroom steps down gently toward baseline.
        let relaxed = lead.observe(128 + ADAPTIVE_RELAX_HOLD_FRAMES as u32, 1);
        assert_eq!(
            relaxed,
            RingLeadUpdate::Relaxed {
                previous: MOBILE_BASE_LEAD_FRAMES + ADAPTIVE_LEAD_STEP_UP_FRAMES,
                current: MOBILE_BASE_LEAD_FRAMES + ADAPTIVE_LEAD_STEP_UP_FRAMES
                    - ADAPTIVE_LEAD_STEP_DOWN_FRAMES,
            }
        );
    }

    #[test]
    fn adaptive_lead_clamps_to_profile_max_and_handles_cursor_wrap() {
        let mut lead = AdaptiveRingLead::new(AdaptiveRingProfile::DesktopWorker);
        let clamped = lead.observe(u32::MAX - 64, 50);
        assert_eq!(
            clamped,
            RingLeadUpdate::Expanded {
                previous: DESKTOP_BASE_LEAD_FRAMES,
                current: DESKTOP_MAX_LEAD_FRAMES,
                underrun_delta: 50,
            }
        );
        assert_eq!(lead.target_lead_frames(), DESKTOP_MAX_LEAD_FRAMES);
        // Wrapped cursor advances by 128 frames without underflow/panic.
        assert_eq!(lead.observe(63, 50), RingLeadUpdate::Unchanged);
    }

    #[test]
    fn proactive_floor_widens_cleanly_and_relaxes_after_hold() {
        let mut lead = AdaptiveRingLead::new(AdaptiveRingProfile::DesktopWorker);
        assert!(lead.apply_proactive_floor(8192));
        assert_eq!(lead.target_lead_frames(), 8192);
        assert!(!lead.apply_proactive_floor(4096));
        assert_eq!(
            lead.observe(ADAPTIVE_RELAX_HOLD_FRAMES as u32, 0),
            RingLeadUpdate::Relaxed {
                previous: 8192,
                current: 8192 - ADAPTIVE_LEAD_STEP_DOWN_FRAMES,
            }
        );
    }

    #[test]
    fn reprime_frames_is_bounded_and_nonzero_across_profiles() {
        for profile in [
            AdaptiveRingProfile::DesktopWorker,
            AdaptiveRingProfile::MobileWorker,
            AdaptiveRingProfile::MainThreadFallback,
        ] {
            let reprime = profile.reprime_frames();
            assert!((128..=WORKLET_REPRIME_CAP_FRAMES).contains(&reprime));
            assert!(reprime <= profile.prime_frames());
        }
    }

    #[test]
    fn scheduled_lookahead_never_exceeds_pool_capacity_at_high_sample_rates() {
        for sr in [44_100.0_f32, 48_000.0, 88_200.0, 96_000.0, 192_000.0] {
            let total_pool_secs =
                (SCHEDULED_POOL_SLOTS * SCHEDULED_SLICE_FRAMES) as f64 / f64::from(sr);
            let safe = max_safe_scheduled_lookahead_secs(sr);
            assert!(
                safe < total_pool_secs,
                "sr={sr}: safe lookahead {safe:.4}s must stay strictly below pool duration {total_pool_secs:.4}s"
            );
            assert!(safe <= SCHEDULED_MAX_LOOKAHEAD_SECS);
        }
        assert!(
            (max_safe_scheduled_lookahead_secs(48_000.0) - SCHEDULED_MAX_LOOKAHEAD_SECS).abs()
                < 1e-6
        );
        assert!(max_safe_scheduled_lookahead_secs(96_000.0) < 0.95);
        assert!(
            (max_safe_scheduled_lookahead_secs(f32::NAN) - SCHEDULED_MAX_LOOKAHEAD_SECS).abs()
                < 1e-6
        );
        assert!(
            (max_safe_scheduled_lookahead_secs(0.0) - SCHEDULED_MAX_LOOKAHEAD_SECS).abs() < 1e-6
        );
    }
}
