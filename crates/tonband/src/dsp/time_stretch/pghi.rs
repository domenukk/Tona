//! Phase Gradient Heap Integration (PGHI), subband transient detection, and peak-prominence
//! tonality gating for multi-channel STFT time-stretching (`no_std + alloc`).
//!
//! Upgrades:
//! - Designed for zero-phase (`fftshift`-centered) Hann STFT frames (no `±π` inter-bin alternation).
//! - Same-channel previous analysis AND synthesis phase seeding (zero flip-flop glitches on
//!   equal-amplitude centered stereo).
//! - Second-order trapezoidal instantaneous-frequency integration for accurate vibrato & FM glides.
//! - Exact per-edge vertical phase differences (`wrap(master_phase[k±1] - master_phase[k])`)
//!   preserving both vertical coherence inside every channel and stereo phase lock across bins.
//! - Active-range restriction `[bin_lo..=bin_hi]` so multi-resolution bands pay zero work outside
//!   their crossover passband and never cross-trigger transient detectors.
//!
//! References:
//! - Z. Pruša & P. L. Søndergaard (2017), "Real-Time Spectrogram Inversion Using Phase Gradient
//!   Heap Integration" (*IEEE/ACM TASLP*).
//! - J. Laroche & M. Dolson (1999), "Improved Phase Vocoder Time-Scale Modification of Audio"
//!   (*IEEE TSAP*).

use alloc::{collections::BinaryHeap, vec, vec::Vec};
use core::{cmp::Ordering, f32::consts::TAU};

/// Number of log-spaced frequency subbands used for localized transient phase resets.
const NUM_TRANSIENT_SUBBANDS: usize = 8;
/// Minimum joint magnitude considered above silence for phase locking.
pub(super) const MAG_DOMINANCE_FLOOR: f32 = 1.0e-7;
/// Exponential moving-average decay factor for per-subband positive spectral flux.
const SUBBAND_FLUX_EMA_DECAY: f32 = 0.82;
/// Base ratio `flux / flux_ema` above which a subband counts as an onset at sensitivity `0.0`.
const SUBBAND_FLUX_RATIO_BASE: f32 = 2.35;
/// Sensitivity slope lowering the onset threshold toward `1.30` at sensitivity `1.0`.
const SUBBAND_FLUX_RATIO_SLOPE: f32 = 1.05;
/// Minimum per-subband frame energy required to trigger a transient onset.
const SUBBAND_ENERGY_FLOOR: f32 = 1.0e-4;
/// Minimum local peak-to-mean ratio to classify a local maximum as a tonal peak.
const TONAL_PEAK_PROMINENCE_RATIO: f32 = 1.65;
/// Half-width (in bins) of the sliding neighborhood used for local tonality estimation.
const TONALITY_NEIGHBORHOOD_RADIUS: usize = 5;
/// Maximum distance (in bins) a tonal IPL peak can rigidly rotate neighboring bins.
const MAX_IPL_LOCK_RADIUS: usize = 12;
/// Maximum instantaneous-frequency jump (in multiples of bin spacing) eligible for trapezoidal IF.
const TRAPEZOIDAL_IF_MAX_JUMP_BINS: f32 = 1.5;
/// Horizontal priority attenuation applied inside active transient subbands for PGHI.
const PGHI_TRANSIENT_HORIZ_WEIGHT: f32 = 0.04;
/// Deterministic noise-phase dispersion amplitude (radians) for non-HPSS low-tonality bins.
const NOISE_PHASE_DISPERSION_RAD: f32 = 0.45;
/// Initial deterministic PRNG state for noise-bin phase decorrelation.
const DEFAULT_NOISE_PRNG_SEED: u32 = 0x9E37_79B9;

#[inline]
pub(super) fn wrap_phase_tau(mut rad: f32) -> f32 {
    rad -= TAU * libm::roundf(rad / TAU);
    rad
}

/// Deterministic xorshift32 yielding a uniform float in `[-1.0, 1.0]`.
#[inline]
fn next_bipolar_f32(state: &mut u32) -> f32 {
    let mut x = *state;
    if x == 0 {
        x = DEFAULT_NOISE_PRNG_SEED;
    }
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    ((x as f32) / (u32::MAX as f32)) * 2.0 - 1.0
}

/// Maps positive FFT bin `k` in `0..=half` onto one of [`NUM_TRANSIENT_SUBBANDS`] log-spaced bands.
#[inline]
fn bin_to_subband(k: usize, half: usize) -> usize {
    if k <= 1 || half <= 2 {
        return 0;
    }
    let ratio = (k as f32) / (half as f32);
    let log2_pos = libm::log2f(ratio.max(1.0 / 256.0)) + (NUM_TRANSIENT_SUBBANDS as f32);
    (log2_pos as usize).min(NUM_TRANSIENT_SUBBANDS - 1)
}

#[derive(Debug, Clone, Copy)]
struct PghiNode {
    priority: f32,
    bin: usize,
    candidate_phase: f32,
}

impl PartialEq for PghiNode {
    fn eq(&self, other: &Self) -> bool {
        self.priority.to_bits() == other.priority.to_bits() && self.bin == other.bin
    }
}

impl Eq for PghiNode {}

impl PartialOrd for PghiNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PghiNode {
    fn cmp(&self, other: &Self) -> Ordering {
        self.priority
            .total_cmp(&other.priority)
            .then_with(|| other.bin.cmp(&self.bin))
    }
}

/// Reusable zero-allocation scratch state for subband transient detection, tonality gating,
/// trapezoidal IF tracking, and PGHI / prominence-gated IPL phase reconstruction.
#[derive(Debug, Clone)]
pub(super) struct PhaseTrackerState {
    subband_flux_ema: [f32; NUM_TRANSIENT_SUBBANDS],
    subband_transient: [bool; NUM_TRANSIENT_SUBBANDS],
    subband_flux_cur: [f32; NUM_TRANSIENT_SUBBANDS],
    subband_energy_cur: [f32; NUM_TRANSIENT_SUBBANDS],
    subband_warmup_frames: u32,
    bin_subband: Vec<usize>,
    prefix_mag: Vec<f32>,
    tonality: Vec<f32>,
    peaks: Vec<bool>,
    nearest_peak: Vec<usize>,
    prev_omega: Vec<f32>,
    has_prev_omega: Vec<bool>,
    horiz_phase: Vec<f32>,
    assigned: Vec<bool>,
    heap: BinaryHeap<PghiNode>,
    noise_rng: u32,
}

/// Inputs for a single STFT frame's phase-propagation step over `[bin_lo..=bin_hi]`.
pub(super) struct FramePhaseInput<'a> {
    pub(crate) bin_lo: usize,
    pub(crate) bin_hi: usize,
    pub(crate) freq_per_bin: f32,
    pub(crate) ana_hop: f32,
    pub(crate) syn_hop: f32,
    pub(crate) transient_sensitivity: f32,
    pub(crate) joint_mag: &'a [f32],
    pub(crate) prev_joint_mag: &'a [f32],
    pub(crate) master_phase: &'a [f32],
    pub(crate) master_prev_same_ch_phase: &'a [f32],
    pub(crate) master_prev_same_ch_syn_phase: &'a [f32],
    /// Optional 3-way HPSS harmonic weights (`[0, 1]`). When `Some`, noise dispersion is handled
    /// cleanly by the dedicated HPSS stochastic noise blend rather than small jitter here.
    pub(crate) hpss_harmonic_weight: Option<&'a [f32]>,
}

impl PhaseTrackerState {
    #[must_use]
    pub(crate) fn new(half: usize) -> Self {
        let bins = half + 1;
        let mut bin_subband = Vec::with_capacity(bins);
        for k in 0..bins {
            bin_subband.push(bin_to_subband(k, half));
        }
        Self {
            subband_flux_ema: [0.0; NUM_TRANSIENT_SUBBANDS],
            subband_transient: [false; NUM_TRANSIENT_SUBBANDS],
            subband_flux_cur: [0.0; NUM_TRANSIENT_SUBBANDS],
            subband_energy_cur: [0.0; NUM_TRANSIENT_SUBBANDS],
            subband_warmup_frames: 0,
            bin_subband,
            prefix_mag: vec![0.0; bins + 1],
            tonality: vec![0.0; bins],
            peaks: vec![false; bins],
            nearest_peak: vec![usize::MAX; bins],
            prev_omega: vec![0.0; bins],
            has_prev_omega: vec![false; bins],
            horiz_phase: vec![0.0; bins],
            assigned: vec![false; bins],
            heap: BinaryHeap::with_capacity(bins * 2),
            noise_rng: DEFAULT_NOISE_PRNG_SEED,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.subband_flux_ema = [0.0; NUM_TRANSIENT_SUBBANDS];
        self.subband_transient = [false; NUM_TRANSIENT_SUBBANDS];
        self.subband_warmup_frames = 0;
        self.prev_omega.fill(0.0);
        self.has_prev_omega.fill(false);
        self.noise_rng = DEFAULT_NOISE_PRNG_SEED;
    }

    #[inline]
    pub(crate) fn next_random_phase(&mut self) -> f32 {
        next_bipolar_f32(&mut self.noise_rng) * core::f32::consts::PI
    }

    fn analyze_subband_transients(&mut self, inp: &FramePhaseInput<'_>, first_frame: bool) {
        self.subband_flux_cur = [0.0; NUM_TRANSIENT_SUBBANDS];
        self.subband_energy_cur = [0.0; NUM_TRANSIENT_SUBBANDS];
        self.subband_transient = [false; NUM_TRANSIENT_SUBBANDS];

        let start = inp.bin_lo.max(1);
        for k in start..=inp.bin_hi {
            let b = self.bin_subband[k];
            let m = inp.joint_mag[k];
            self.subband_energy_cur[b] += m * m;
            if k >= 2 {
                let diff = m - inp.prev_joint_mag[k];
                if diff > 0.0 {
                    self.subband_flux_cur[b] += diff;
                }
            }
        }

        let sens = if inp.transient_sensitivity.is_finite() {
            inp.transient_sensitivity.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let ratio_thresh = SUBBAND_FLUX_RATIO_BASE - SUBBAND_FLUX_RATIO_SLOPE * sens;

        if first_frame {
            self.subband_flux_ema = self.subband_flux_cur;
            self.subband_warmup_frames = 1;
            return;
        }

        let in_warmup = self.subband_warmup_frames < 3;
        for b in 0..NUM_TRANSIENT_SUBBANDS {
            let flux = self.subband_flux_cur[b];
            let ema = self.subband_flux_ema[b];
            let energy = self.subband_energy_cur[b];
            let triggered = energy > SUBBAND_ENERGY_FLOOR
                && ((ema > 1.0e-6 && flux > ema * ratio_thresh)
                    || (!in_warmup && ema <= 1.0e-6 && flux > 1.0e-2));
            self.subband_transient[b] = triggered;
            let decay = if in_warmup {
                0.5
            } else {
                SUBBAND_FLUX_EMA_DECAY
            };
            self.subband_flux_ema[b] = ema * decay + flux * (1.0 - decay);
        }
        self.subband_warmup_frames = self.subband_warmup_frames.saturating_add(1);
    }

    fn analyze_tonality_and_peaks(&mut self, joint_mag: &[f32], bin_lo: usize, bin_hi: usize) {
        self.prefix_mag[bin_lo] = 0.0;
        for k in bin_lo..=bin_hi {
            self.prefix_mag[k + 1] = self.prefix_mag[k] + joint_mag[k];
        }
        for k in bin_lo..=bin_hi {
            self.peaks[k] = false;
            let lo = k.saturating_sub(TONALITY_NEIGHBORHOOD_RADIUS).max(bin_lo);
            let hi = (k + TONALITY_NEIGHBORHOOD_RADIUS).min(bin_hi);
            let count = (hi - lo + 1) as f32;
            let local_mean = (self.prefix_mag[hi + 1] - self.prefix_mag[lo]) / count;
            let m = joint_mag[k];
            let ratio = if local_mean > MAG_DOMINANCE_FLOOR {
                m / local_mean
            } else {
                0.0
            };
            self.tonality[k] = ((ratio - 1.1) / 1.3).clamp(0.0, 1.0);
            if k > bin_lo
                && k < bin_hi
                && m > MAG_DOMINANCE_FLOOR
                && m > joint_mag[k - 1]
                && m >= joint_mag[k + 1]
                && ratio >= TONAL_PEAK_PROMINENCE_RATIO
            {
                self.peaks[k] = true;
            }
        }
    }

    fn compute_horizontal_candidates(&mut self, inp: &FramePhaseInput<'_>) {
        let max_trap_jump = inp.freq_per_bin * TRAPEZOIDAL_IF_MAX_JUMP_BINS;
        for k in inp.bin_lo..=inp.bin_hi {
            let nominal_omega = inp.freq_per_bin * (k as f32);
            let expected = nominal_omega * inp.ana_hop;
            let delta =
                wrap_phase_tau(inp.master_phase[k] - inp.master_prev_same_ch_phase[k] - expected);
            let omega = nominal_omega + delta / inp.ana_hop;
            let is_trans = self.subband_transient[self.bin_subband[k]];
            let m_cur = inp.joint_mag[k];
            let m_prev = inp.prev_joint_mag[k];
            let omega_eff = if !is_trans
                && self.has_prev_omega[k]
                && m_cur > MAG_DOMINANCE_FLOOR
                && m_prev > MAG_DOMINANCE_FLOOR
                && (omega - self.prev_omega[k]).abs() <= max_trap_jump
            {
                f32::midpoint(self.prev_omega[k], omega)
            } else {
                omega
            };
            self.prev_omega[k] = omega;
            self.has_prev_omega[k] = m_cur > MAG_DOMINANCE_FLOOR;
            // Seed strictly from the same dominant channel's previous synthesized phase!
            self.horiz_phase[k] =
                wrap_phase_tau(inp.master_prev_same_ch_syn_phase[k] + omega_eff * inp.syn_hop);
        }
    }

    /// Updates `master_phase_accum[bin_lo..=bin_hi]` using zero-phase trapezoidal PGHI with
    /// exact per-edge vertical gradients and subband transient anchors.
    pub(crate) fn update_pghi(
        &mut self,
        inp: &FramePhaseInput<'_>,
        first_frame: bool,
        master_phase_accum: &mut [f32],
    ) {
        let bin_lo = inp.bin_lo;
        let bin_hi = inp.bin_hi;
        self.analyze_subband_transients(inp, first_frame);
        self.analyze_tonality_and_peaks(inp.joint_mag, bin_lo, bin_hi);

        if first_frame {
            master_phase_accum[bin_lo..=bin_hi].copy_from_slice(&inp.master_phase[bin_lo..=bin_hi]);
            self.has_prev_omega[bin_lo..=bin_hi].fill(false);
            return;
        }

        self.compute_horizontal_candidates(inp);
        self.assigned[bin_lo..=bin_hi].fill(false);
        self.heap.clear();
        let has_hpss = inp.hpss_harmonic_weight.is_some();

        for k in bin_lo..=bin_hi {
            let m_cur = inp.joint_mag[k];
            let m_prev = inp.prev_joint_mag[k];
            let tonal = match inp.hpss_harmonic_weight {
                Some(wh) => self.tonality[k].max(wh[k]),
                None => self.tonality[k],
            };
            let is_trans = !has_hpss && self.subband_transient[self.bin_subband[k]];
            if is_trans {
                let anchor_prio = m_cur * (1.0 + 0.5 * tonal);
                self.heap.push(PghiNode {
                    priority: anchor_prio,
                    bin: k,
                    candidate_phase: inp.master_phase[k],
                });
                self.heap.push(PghiNode {
                    priority: m_cur.min(m_prev) * PGHI_TRANSIENT_HORIZ_WEIGHT,
                    bin: k,
                    candidate_phase: self.horiz_phase[k],
                });
            } else {
                // Prioritize horizontal propagation from strong persistent tonal peaks.
                let horiz_prio = m_cur.min(m_prev) * (0.35 + 0.65 * tonal);
                self.heap.push(PghiNode {
                    priority: horiz_prio,
                    bin: k,
                    candidate_phase: self.horiz_phase[k],
                });
            }
        }

        while let Some(node) = self.heap.pop() {
            let k = node.bin;
            if self.assigned[k] {
                continue;
            }
            self.assigned[k] = true;
            let is_trans = !has_hpss && self.subband_transient[self.bin_subband[k]];
            let tonal = match inp.hpss_harmonic_weight {
                Some(wh) => self.tonality[k].max(wh[k]),
                None => self.tonality[k],
            };

            let final_phi = if !has_hpss && !is_trans && tonal < 0.15 {
                let jitter = next_bipolar_f32(&mut self.noise_rng) * NOISE_PHASE_DISPERSION_RAD;
                wrap_phase_tau(self.horiz_phase[k] + jitter)
            } else {
                node.candidate_phase
            };
            master_phase_accum[k] = final_phi;

            if is_trans || tonal >= 0.25 {
                // Exact per-edge vertical delta preserves both vertical coherence in every channel
                // and inter-channel phase offsets even across dominant-channel transitions.
                if k > bin_lo && !self.assigned[k - 1] && inp.joint_mag[k - 1] > MAG_DOMINANCE_FLOOR
                {
                    let edge = wrap_phase_tau(inp.master_phase[k] - inp.master_phase[k - 1]);
                    self.heap.push(PghiNode {
                        priority: inp.joint_mag[k - 1],
                        bin: k - 1,
                        candidate_phase: wrap_phase_tau(final_phi - edge),
                    });
                }
                if k < bin_hi && !self.assigned[k + 1] && inp.joint_mag[k + 1] > MAG_DOMINANCE_FLOOR
                {
                    let edge = wrap_phase_tau(inp.master_phase[k + 1] - inp.master_phase[k]);
                    self.heap.push(PghiNode {
                        priority: inp.joint_mag[k + 1],
                        bin: k + 1,
                        candidate_phase: wrap_phase_tau(final_phi + edge),
                    });
                }
            }
        }
    }

    /// Updates `master_phase_accum[bin_lo..=bin_hi]` using prominence-gated,
    /// subband-transient-aware Laroche–Dolson Identity Phase Locking (IPL).
    pub(crate) fn update_ipl(
        &mut self,
        inp: &FramePhaseInput<'_>,
        first_frame: bool,
        master_phase_accum: &mut [f32],
    ) {
        let bin_lo = inp.bin_lo;
        let bin_hi = inp.bin_hi;
        self.analyze_subband_transients(inp, first_frame);
        self.analyze_tonality_and_peaks(inp.joint_mag, bin_lo, bin_hi);

        if first_frame {
            master_phase_accum[bin_lo..=bin_hi].copy_from_slice(&inp.master_phase[bin_lo..=bin_hi]);
            self.has_prev_omega[bin_lo..=bin_hi].fill(false);
            return;
        }

        self.compute_horizontal_candidates(inp);

        self.nearest_peak[bin_lo..=bin_hi].fill(usize::MAX);
        let mut last_p = usize::MAX;
        for k in bin_lo..=bin_hi {
            if self.peaks[k] {
                last_p = k;
            }
            if last_p != usize::MAX && k - last_p <= MAX_IPL_LOCK_RADIUS {
                self.nearest_peak[k] = last_p;
            }
        }
        let mut next_p = usize::MAX;
        for k in (bin_lo..=bin_hi).rev() {
            if self.peaks[k] {
                next_p = k;
            }
            if next_p != usize::MAX && next_p - k <= MAX_IPL_LOCK_RADIUS {
                let cur_p = self.nearest_peak[k];
                if cur_p == usize::MAX || next_p - k < k - cur_p {
                    self.nearest_peak[k] = next_p;
                }
            }
        }

        for k in bin_lo..=bin_hi {
            if self.subband_transient[self.bin_subband[k]] {
                master_phase_accum[k] = inp.master_phase[k];
                continue;
            }
            let p = self.nearest_peak[k];
            master_phase_accum[k] = if p == usize::MAX {
                self.horiz_phase[k]
            } else {
                let theta_p = wrap_phase_tau(self.horiz_phase[p] - inp.master_phase[p]);
                wrap_phase_tau(inp.master_phase[k] + theta_p)
            };
        }
    }
}
