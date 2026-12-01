//! Transient-locked, Hann-windowed multi-grain time/pitch warp engine (`Beats` mode).
//!
//! Decouples `time_ratio` (master timeline progression at `1.0 / time_ratio`) from
//! `pitch_ratio` (internal grain playback speed `2^(pitch_semitones / 12.0)`),
//! eliminating pitch-shift coupling and rectangular-wrap click discontinuities.

use alloc::{vec, vec::Vec};

use crate::{
    fast_math::{FastMathExt, ext::MissingFloatExt},
    modules::warp::WarpKernel,
};

/// Total number of grain slots in `BeatSyncGranularWarpKernel`.
pub const NUM_WARP_GRAINS: usize = 8;
/// Default grain size in samples (~46 ms at 44.1 kHz).
pub const DEFAULT_GRAIN_SIZE: usize = 2048;
/// Minimum allowed grain size in samples.
pub const MIN_GRAIN_SIZE: usize = 64;
/// Maximum allowed grain size in samples.
pub const MAX_GRAIN_SIZE: usize = 8192;
/// Power-of-two circular input buffer capacity in samples.
pub const GRANULAR_RING_SIZE: usize = 65536;
const GRANULAR_RING_MASK: usize = GRANULAR_RING_SIZE - 1;
/// Maximum input chunk processed per internal sub-step.
const MAX_SUB_CHUNK: usize = 4096;

/// Fast-to-slow envelope ratio threshold for transient onset detection.
pub const TRANSIENT_ONSET_RATIO: f32 = 2.2;
const FAST_ENV_ATTACK_COEFF: f32 = 0.25;
const FAST_ENV_RELEASE_COEFF: f32 = 0.02;
const SLOW_ENV_COEFF: f32 = 0.002;
const MIN_TRANSIENT_FLOOR: f32 = 0.015;
const MIN_TRANSIENT_COOLDOWN: usize = 512;

/// WSOLA cross-correlation search radius in samples for phase-coherent grain transitions.
const WSOLA_SEARCH_RADIUS: isize = 128;
/// WSOLA correlation template length in samples.
const WSOLA_CORR_LEN: usize = 64;

const MIN_TIME_RATIO: f32 = 0.1;
const MAX_TIME_RATIO: f32 = 10.0;
const MIN_PITCH_RATIO: f32 = 0.0625;
const MAX_PITCH_RATIO: f32 = 16.0;
const OFF_MODE_DECAY_RATE: f32 = 0.9992;

/// Transient loop behavior when time-stretching between detected percussive onsets.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransientLoopMode {
    /// Decay grain tail naturally after passing segment boundary.
    #[default]
    Off = 0,
    /// Loop forward from the current transient anchor.
    Forward = 1,
    /// Loop back-and-forth (ping-pong) across the decay tail between transients.
    PingPong = 2,
}

impl TransientLoopMode {
    /// Converts a numeric control parameter (`0.0`, `1.0`, `2.0`) to `TransientLoopMode`.
    #[must_use]
    pub fn from_control(value: f32) -> Self {
        match value.fast_round() as i32 {
            0 => Self::Off,
            1 => Self::Forward,
            2 => Self::PingPong,
            other => {
                crate::logging::debug!(
                    "Out-of-range TransientLoopMode control value {other}, clamping"
                );
                if other < 0 { Self::Off } else { Self::PingPong }
            }
        }
    }
}

/// State of an individual Hann-windowed grain in `BeatSyncGranularWarpKernel`.
#[derive(Debug, Clone, Copy)]
pub struct WarpGrain {
    pub active: bool,
    pub read_pos: f64,
    pub window_phase: f32,
    pub direction: f32,
    pub spawn_anchor: f64,
    pub envelope_gain: f32,
}

impl Default for WarpGrain {
    fn default() -> Self {
        Self {
            active: false,
            read_pos: 0.0,
            window_phase: 0.0,
            direction: 1.0,
            spawn_anchor: 0.0,
            envelope_gain: 1.0,
        }
    }
}

/// Beat-synchronized granular warp kernel optimized for percussive and rhythmic audio content.
#[derive(Debug, Clone)]
pub struct BeatSyncGranularWarpKernel {
    pub input_ring: Vec<f32>,
    pub input_write: usize,
    pub total_input_written: usize,
    pub window: Vec<f32>,
    pub grain_size: usize,
    pub grains: [WarpGrain; NUM_WARP_GRAINS],
    pub timeline_pos: f64,
    pub read_phase: f32,
    pub fast_env: f32,
    pub slow_env: f32,
    pub transient_cooldown: usize,
    pub last_transient_pos: usize,
    pub pending_transient: bool,
    pub loop_mode: TransientLoopMode,
}

impl Default for BeatSyncGranularWarpKernel {
    fn default() -> Self {
        Self::new(DEFAULT_GRAIN_SIZE)
    }
}

impl BeatSyncGranularWarpKernel {
    /// Creates a new `BeatSyncGranularWarpKernel` with the specified grain size.
    #[must_use]
    pub fn new(grain_size: usize) -> Self {
        let grain_size = grain_size.clamp(MIN_GRAIN_SIZE, MAX_GRAIN_SIZE);
        let mut window = vec![0.0f32; grain_size];
        for (i, w) in window.iter_mut().enumerate() {
            let theta = i as f32 / grain_size as f32;
            *w = 0.5 - 0.5 * crate::fast_math::fast_cos(core::f32::consts::TAU * theta);
        }
        let mut grains = [WarpGrain::default(); NUM_WARP_GRAINS];
        grains[0] = WarpGrain {
            active: true,
            window_phase: 0.5,
            ..WarpGrain::default()
        };
        grains[1] = WarpGrain {
            active: true,
            window_phase: 0.0,
            ..WarpGrain::default()
        };
        Self {
            input_ring: vec![0.0; GRANULAR_RING_SIZE],
            input_write: 0,
            total_input_written: 0,
            window,
            grain_size,
            grains,
            timeline_pos: 0.0,
            read_phase: 0.0,
            fast_env: 0.0,
            slow_env: 0.0,
            transient_cooldown: 0,
            last_transient_pos: 0,
            pending_transient: false,
            loop_mode: TransientLoopMode::Off,
        }
    }

    /// Updates the active grain size in samples without allocating on the audio thread.
    pub fn set_grain_size(&mut self, grain_size: usize) {
        self.grain_size = grain_size.clamp(MIN_GRAIN_SIZE, MAX_GRAIN_SIZE);
    }

    /// Sets the transient loop mode (`Off`, `Forward`, `PingPong`).
    pub const fn set_loop_mode(&mut self, loop_mode: TransientLoopMode) {
        self.loop_mode = loop_mode;
    }

    #[inline]
    fn sample_at(&self, abs_idx: isize) -> f32 {
        if self.total_input_written == 0 {
            return 0.0;
        }
        let max_idx = (self.total_input_written - 1) as isize;
        let min_idx = (self.total_input_written.saturating_sub(GRANULAR_RING_SIZE)) as isize;
        self.input_ring[(abs_idx.clamp(min_idx, max_idx) as usize) & GRANULAR_RING_MASK]
    }

    /// Evaluates 4-point cubic Hermite interpolation at fractional sample position `pos`.
    #[inline]
    fn hermite_read(&self, pos: f64) -> f32 {
        let floor_pos = libm::floor(pos);
        let frac = (pos - floor_pos) as f32;
        let idx1 = floor_pos as isize;
        let (y0, y1, y2, y3) = (
            self.sample_at(idx1 - 1),
            self.sample_at(idx1),
            self.sample_at(idx1 + 1),
            self.sample_at(idx1 + 2),
        );
        let c0 = y1;
        let c1 = 0.5 * (y2 - y0);
        let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
        ((c3 * frac + c2) * frac + c1) * frac + c0
    }

    /// Finds the sub-sample phase-aligned spawn position near `target_pos` that maximizes
    /// waveform cross-correlation with the partner grain at `partner_pos`.
    fn align_grain_phase_wsola(&self, partner_pos: f64, target_pos: f64) -> f64 {
        if self.total_input_written < WSOLA_CORR_LEN * 2 {
            return target_pos;
        }
        let ref_base = libm::floor(partner_pos) as isize;
        let partner_frac = partner_pos - libm::floor(partner_pos);
        let target_base = libm::floor(target_pos) as isize;
        let max_valid = (self.total_input_written.saturating_sub(WSOLA_CORR_LEN + 4)) as isize;
        let min_valid = (self
            .total_input_written
            .saturating_sub(GRANULAR_RING_SIZE - 4)) as isize;

        let mut best_offset: isize = 0;
        let mut best_corr = f32::NEG_INFINITY;

        // Coarse stride-2 search followed by local stride-1 refinement
        let mut delta = -WSOLA_SEARCH_RADIUS;
        while delta <= WSOLA_SEARCH_RADIUS {
            let cand_base = (target_base + delta).clamp(min_valid, max_valid);
            let mut corr = 0.0f32;
            for m in (0..WSOLA_CORR_LEN).step_by(2) {
                let r_s = self.sample_at(ref_base + m as isize);
                let c_s = self.sample_at(cand_base + m as isize);
                corr += r_s * c_s;
            }
            if corr > best_corr {
                best_corr = corr;
                best_offset = cand_base - target_base;
            }
            delta += 2;
        }

        let fine_center = best_offset;
        let mut corr_vals = [0.0f32; 3];
        for (slot, d) in ((fine_center - 1)..=(fine_center + 1)).enumerate() {
            let cand_base = (target_base + d).clamp(min_valid, max_valid);
            let mut corr = 0.0f32;
            for m in 0..WSOLA_CORR_LEN {
                let r_s = self.sample_at(ref_base + m as isize);
                let c_s = self.sample_at(cand_base + m as isize);
                corr += r_s * c_s;
            }
            corr_vals[slot] = corr;
            if corr > best_corr {
                best_corr = corr;
                best_offset = cand_base - target_base;
            }
        }

        let denom = corr_vals[0] - 2.0 * corr_vals[1] + corr_vals[2];
        let sub_sample = if denom.abs() > 1e-6 && best_offset == fine_center {
            (0.5 * (corr_vals[0] - corr_vals[2]) / denom).clamp(-0.5, 0.5)
        } else {
            0.0
        };

        let aligned = (target_base + best_offset) as f64 + f64::from(sub_sample) + partner_frac;
        aligned.clamp(min_valid as f64, max_valid.max(1) as f64)
    }

    fn respawn_grain(
        &mut self,
        grain_idx: usize,
        partner_idx: usize,
        time_ratio: f32,
        pitch_ratio: f32,
    ) {
        let partner_pos = self.grains[partner_idx].read_pos;
        if (time_ratio - 1.0).abs() < 1e-4
            && (pitch_ratio - 1.0).abs() < 1e-4
            && !self.pending_transient
        {
            self.grains[grain_idx].read_pos = partner_pos;
            self.grains[grain_idx].direction = 1.0;
            self.grains[grain_idx].spawn_anchor = partner_pos;
            self.grains[grain_idx].envelope_gain = 1.0;
            return;
        }

        let max_pos = self.total_input_written.saturating_sub(4).max(1) as f64;
        let min_pos = self
            .total_input_written
            .saturating_sub(GRANULAR_RING_SIZE - 4) as f64;
        let clamped_timeline = self.timeline_pos.clamp(min_pos, max_pos);

        let spawn_pos = if self.pending_transient {
            let trans_pos = (self.last_transient_pos as f64).clamp(min_pos, max_pos);
            if (trans_pos - clamped_timeline).abs() <= (self.grain_size as f64 * 1.5) {
                self.pending_transient = false;
                trans_pos
            } else {
                self.align_grain_phase_wsola(partner_pos, clamped_timeline)
            }
        } else {
            self.align_grain_phase_wsola(partner_pos, clamped_timeline)
        };

        let direction = match self.loop_mode {
            TransientLoopMode::Off | TransientLoopMode::Forward => 1.0,
            TransientLoopMode::PingPong => {
                if time_ratio > 1.05 && self.grains[partner_idx].direction > 0.0 {
                    -1.0
                } else {
                    1.0
                }
            }
        };

        self.grains[grain_idx].read_pos = spawn_pos;
        self.grains[grain_idx].direction = direction;
        self.grains[grain_idx].spawn_anchor = spawn_pos;
        self.grains[grain_idx].envelope_gain = 1.0;
    }

    fn process_sub_chunk(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        time_ratio_start: f32,
        time_ratio_end: f32,
        pitch_ratio_start: f32,
        pitch_ratio_end: f32,
    ) {
        let len = output.len();
        if len == 0 {
            return;
        }

        for &sample in input {
            let s = if sample.is_finite() { sample } else { 0.0 };
            self.input_ring[self.input_write] = s;
            self.input_write = (self.input_write + 1) & GRANULAR_RING_MASK;

            let abs_s = s.abs();
            if self.total_input_written == 0 {
                self.fast_env = abs_s;
                self.slow_env = abs_s;
            } else {
                let fast_coeff = if abs_s > self.fast_env {
                    FAST_ENV_ATTACK_COEFF
                } else {
                    FAST_ENV_RELEASE_COEFF
                };
                self.fast_env += fast_coeff * (abs_s - self.fast_env);
                self.slow_env += SLOW_ENV_COEFF * (abs_s - self.slow_env);

                if self.transient_cooldown > 0 {
                    self.transient_cooldown -= 1;
                } else if self.fast_env > self.slow_env * TRANSIENT_ONSET_RATIO
                    && self.fast_env > MIN_TRANSIENT_FLOOR
                {
                    self.last_transient_pos = self.total_input_written;
                    self.pending_transient = true;
                    self.transient_cooldown = MIN_TRANSIENT_COOLDOWN;
                }
            }
            self.total_input_written += 1;
        }

        let inv_len = 1.0 / (len as f32);
        let phase_step = 1.0 / (self.grain_size.max(MIN_GRAIN_SIZE) as f32);
        let max_read_pos = self.total_input_written.saturating_sub(3).max(1) as f64;
        let min_read_pos = self
            .total_input_written
            .saturating_sub(GRANULAR_RING_SIZE - 4) as f64;

        for (i, out_slot) in output.iter_mut().enumerate() {
            let t = i as f32 * inv_len;
            let time_ratio = (time_ratio_start + t * (time_ratio_end - time_ratio_start))
                .clamp(MIN_TIME_RATIO, MAX_TIME_RATIO);
            let pitch_ratio = (pitch_ratio_start + t * (pitch_ratio_end - pitch_ratio_start))
                .clamp(MIN_PITCH_RATIO, MAX_PITCH_RATIO);

            let theta0 = self.grains[0].window_phase;
            let w0 = 0.5 - 0.5 * crate::fast_math::fast_cos(core::f32::consts::TAU * theta0);
            let w1 = 1.0 - w0;

            let s0 = self.hermite_read(self.grains[0].read_pos) * self.grains[0].envelope_gain;
            let s1 = self.hermite_read(self.grains[1].read_pos) * self.grains[1].envelope_gain;
            *out_slot = w0 * s0 + w1 * s1;

            self.timeline_pos =
                (self.timeline_pos + 1.0 / f64::from(time_ratio)).clamp(min_read_pos, max_read_pos);

            for g in 0..2 {
                let next_pos =
                    self.grains[g].read_pos + f64::from(pitch_ratio * self.grains[g].direction);
                if next_pos > max_read_pos || next_pos < min_read_pos {
                    match self.loop_mode {
                        TransientLoopMode::Off => {
                            self.grains[g].read_pos = next_pos.clamp(min_read_pos, max_read_pos);
                            if time_ratio > 1.05 {
                                self.grains[g].envelope_gain *= OFF_MODE_DECAY_RATE;
                            }
                        }
                        TransientLoopMode::Forward => {
                            let span = (max_read_pos - self.grains[g].spawn_anchor).max(1.0);
                            self.grains[g].read_pos = self.grains[g].spawn_anchor
                                + MissingFloatExt::rem_euclid(
                                    next_pos - self.grains[g].spawn_anchor,
                                    span,
                                );
                        }
                        TransientLoopMode::PingPong => {
                            self.grains[g].direction = -self.grains[g].direction;
                            self.grains[g].read_pos = next_pos.clamp(min_read_pos, max_read_pos);
                        }
                    }
                } else {
                    self.grains[g].read_pos = next_pos;
                }
            }

            let prev_theta0 = self.grains[0].window_phase;
            let next_theta0 = prev_theta0 + phase_step;
            if next_theta0 >= 1.0 {
                self.grains[0].window_phase = next_theta0 - 1.0;
                self.grains[1].window_phase = libm::modff(self.grains[0].window_phase + 0.5).0;
                self.respawn_grain(0, 1, time_ratio, pitch_ratio);
            } else if prev_theta0 < 0.5 && next_theta0 >= 0.5 {
                self.grains[0].window_phase = next_theta0;
                self.grains[1].window_phase = next_theta0 - 0.5;
                self.respawn_grain(1, 0, time_ratio, pitch_ratio);
            } else {
                self.grains[0].window_phase = next_theta0;
                self.grains[1].window_phase = libm::modff(next_theta0 + 0.5).0;
            }
        }

        let ring_len_f32 = self.input_ring.len() as f32;
        if !self.read_phase.is_finite() {
            self.read_phase = 0.0;
        }
        self.read_phase = crate::dsp::rem_euclid_f32(
            self.read_phase + (len as f32) / time_ratio_end.max(MIN_TIME_RATIO),
            ring_len_f32,
        );
    }

    /// Anchors the granular read cursor directly to the current input write head at a warp marker.
    pub const fn anchor_to_current_write(&mut self) {
        let pos = self.total_input_written as f64;
        self.timeline_pos = pos;
        self.grains[0].read_pos = pos;
        self.grains[0].spawn_anchor = pos;
        self.grains[0].window_phase = 0.5;
        self.grains[0].envelope_gain = 1.0;
        self.grains[1].read_pos = pos;
        self.grains[1].spawn_anchor = pos;
        self.grains[1].window_phase = 0.0;
        self.grains[1].envelope_gain = 1.0;
    }

    /// Estimates fundamental pitch period in samples (`64..=1024`) via autocorrelation for PSOLA.
    #[must_use]
    pub fn estimate_pitch_period(&self) -> usize {
        if self.total_input_written < 2048 {
            return 256;
        }
        let base = (self.total_input_written.saturating_sub(1536)) as isize;
        let mut best_lag = 256usize;
        let mut best_corr = f32::NEG_INFINITY;
        for lag in (48..=768).step_by(2) {
            let mut sum = 0.0f32;
            for m in (0..256).step_by(4) {
                let a = self.sample_at(base + m as isize);
                let b = self.sample_at(base + (m + lag) as isize);
                sum += a * b;
            }
            if sum > best_corr {
                best_corr = sum;
                best_lag = lag;
            }
        }
        (best_lag * 2).clamp(MIN_GRAIN_SIZE, 2048)
    }

    /// Processes a block in `Tones` mode (Pitch-Synchronous Overlap-Add locked to `2 * P_0`).
    pub fn process_tones_psola(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        tr0: f32,
        tr1: f32,
        pr0: f32,
        pr1: f32,
    ) {
        let psola_grain = self.estimate_pitch_period();
        self.grain_size = psola_grain;
        self.loop_mode = TransientLoopMode::Forward;
        self.process_block(input, output, (tr0, tr1), (pr0, pr1), false);
    }

    /// Processes a block in `Texture` mode (4-grain decorrelated Hann grain cloud with flux jitter).
    pub fn process_texture_cloud(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        tr0: f32,
        tr1: f32,
        pr0: f32,
        pr1: f32,
    ) {
        const DETUNE_MULTS: [f64; 4] = [0.997, 1.002, 0.994, 1.005];
        let len = output.len();
        if len == 0 {
            return;
        }
        for &sample in input {
            let s = if sample.is_finite() { sample } else { 0.0 };
            self.input_ring[self.input_write] = s;
            self.input_write = (self.input_write + 1) & GRANULAR_RING_MASK;
            self.total_input_written += 1;
        }
        let max_read_pos = self.total_input_written.saturating_sub(3).max(1) as f64;
        let min_read_pos = self
            .total_input_written
            .saturating_sub(GRANULAR_RING_SIZE - 4) as f64;
        let phase_step = 1.0 / (self.grain_size.max(MIN_GRAIN_SIZE) as f32);
        let inv_len = 1.0 / (len as f32);

        if !self.grains[2].active || !self.grains[3].active {
            for k in 0..4 {
                self.grains[k].active = true;
                self.grains[k].window_phase = (k as f32) * 0.25;
                self.grains[k].read_pos = self.timeline_pos.clamp(min_read_pos, max_read_pos);
            }
        }

        for (i, out_slot) in output.iter_mut().enumerate() {
            let t = (i as f32) * inv_len;
            let tr = (tr0 + t * (tr1 - tr0)).clamp(MIN_TIME_RATIO, MAX_TIME_RATIO);
            let pr = (pr0 + t * (pr1 - pr0)).clamp(MIN_PITCH_RATIO, MAX_PITCH_RATIO);

            let mut acc = 0.0f32;
            for (k, &detune_mult) in DETUNE_MULTS.iter().enumerate() {
                let theta = self.grains[k].window_phase;
                let w = 0.5 - 0.5 * crate::fast_math::fast_cos(core::f32::consts::TAU * theta);
                acc += w * self.hermite_read(self.grains[k].read_pos);

                let next_pos = self.grains[k].read_pos + f64::from(pr) * detune_mult;
                self.grains[k].read_pos = next_pos.clamp(min_read_pos, max_read_pos);

                let next_theta = theta + phase_step;
                if next_theta >= 1.0 {
                    self.grains[k].window_phase = next_theta - 1.0;
                    let hash = ((self.total_input_written.wrapping_add(i * 17 + k * 131)) as u32)
                        .wrapping_mul(0x9E37_79B9);
                    let jitter_norm = ((hash >> 8) as f32) * (1.0 / 16_777_216.0) - 0.5;
                    let flux_offset = f64::from(jitter_norm * (self.grain_size as f32) * 0.18);
                    self.grains[k].read_pos =
                        (self.timeline_pos + flux_offset).clamp(min_read_pos, max_read_pos);
                } else {
                    self.grains[k].window_phase = next_theta;
                }
            }
            *out_slot = acc * 0.5;
            self.timeline_pos =
                (self.timeline_pos + 1.0 / f64::from(tr)).clamp(min_read_pos, max_read_pos);
        }
    }

    /// Processes a block in `RePitch` varispeed mode where playback speed scales as `1.0 / time_ratio`.
    pub fn process_repitch(&mut self, input: &[f32], output: &mut [f32], tr0: f32, tr1: f32) {
        let len = output.len();
        if len == 0 {
            return;
        }
        for &sample in input {
            let s = if sample.is_finite() { sample } else { 0.0 };
            self.input_ring[self.input_write] = s;
            self.input_write = (self.input_write + 1) & GRANULAR_RING_MASK;
            self.total_input_written += 1;
        }
        let max_read_pos = self.total_input_written.saturating_sub(3).max(1) as f64;
        let min_read_pos = self
            .total_input_written
            .saturating_sub(GRANULAR_RING_SIZE - 4) as f64;
        let inv_len = 1.0 / (len as f32);
        for (i, out_slot) in output.iter_mut().enumerate() {
            let t = (i as f32) * inv_len;
            let tr = (tr0 + t * (tr1 - tr0)).clamp(MIN_TIME_RATIO, MAX_TIME_RATIO);
            let varispeed_step = 1.0 / f64::from(tr);
            *out_slot = self.hermite_read(self.timeline_pos);
            self.timeline_pos =
                (self.timeline_pos + varispeed_step).clamp(min_read_pos, max_read_pos);
        }
    }
}

impl WarpKernel for BeatSyncGranularWarpKernel {
    fn reset(&mut self) {
        self.input_ring.fill(0.0);
        self.input_write = 0;
        self.total_input_written = 0;
        self.timeline_pos = 0.0;
        self.read_phase = 0.0;
        self.fast_env = 0.0;
        self.slow_env = 0.0;
        self.transient_cooldown = 0;
        self.last_transient_pos = 0;
        self.pending_transient = false;
        for g in &mut self.grains {
            *g = WarpGrain::default();
        }
        self.grains[0].active = true;
        self.grains[0].window_phase = 0.5;
        self.grains[1].active = true;
        self.grains[1].window_phase = 0.0;
    }

    fn process_block(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        (time_ratio_start, time_ratio_end): (f32, f32),
        (pitch_ratio_start, pitch_ratio_end): (f32, f32),
        _formant_preserve: bool,
    ) {
        let total_len = output.len();
        if total_len == 0 {
            return;
        }
        let mut offset = 0;
        while offset < total_len {
            let chunk_len = (total_len - offset).min(MAX_SUB_CHUNK);
            let in_start = (offset * input.len()) / total_len;
            let in_end =
                (((offset + chunk_len) * input.len()).div_ceil(total_len)).min(input.len());
            let in_slice = if in_start < in_end {
                &input[in_start..in_end]
            } else {
                &[]
            };
            let t0 = offset as f32 / total_len as f32;
            let t1 = (offset + chunk_len) as f32 / total_len as f32;
            let tr0 = time_ratio_start + t0 * (time_ratio_end - time_ratio_start);
            let tr1 = time_ratio_start + t1 * (time_ratio_end - time_ratio_start);
            let pr0 = pitch_ratio_start + t0 * (pitch_ratio_end - pitch_ratio_start);
            let pr1 = pitch_ratio_start + t1 * (pitch_ratio_end - pitch_ratio_start);
            self.process_sub_chunk(
                in_slice,
                &mut output[offset..(offset + chunk_len)],
                tr0,
                tr1,
                pr0,
                pr1,
            );
            offset += chunk_len;
        }
    }
}
