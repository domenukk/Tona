//! Zero-allocation post-mix Master Punch-In FX DSP processor with pre-allocated stereo stutter
//! ring buffer (`~2.7 s` @ 48 kHz), independent per-pad bitmask hold/release, Buffer-Repeat
//! Stutter with 3 ms de-click crossfade, Tape-Stop pitch ramp, Bitcrush, Rhythmic Gate,
//! DJ LP/HP SVF sweeps, Space Wash, and Sub Drop (`M39.7`).

use alloc::{vec, vec::Vec};

use crate::runtime::live_control::PunchInFxKind;

/// Total number of independent [`PunchInFxKind`] performance pads.
pub const PUNCH_IN_FX_COUNT: usize = 11;

const MIN_RING_SECONDS: f32 = 2.1;
const MIN_RING_FRAMES: usize = 16_384;
const MAX_RING_FRAMES: usize = 524_288;
const STUTTER_DECLICK_SECS: f32 = 0.003;
const GATE_ENV_SECS: f32 = 0.002;
const SMOOTH_RAMP_SECS: f32 = 0.004;
const FILTER_CUTOFF_SMOOTH_SECS: f32 = 0.012;
const TAPE_RECOVER_SECS: f32 = 0.080;
const MIN_PUNCH_SR_HZ: f32 = 8_000.0;
const MAX_PUNCH_SR_HZ: f32 = 192_000.0;
const MIN_PUNCH_BPM: f64 = 20.0;

const SOFT_LIMIT_KNEE_THRESHOLD: f32 = 0.95;
const SOFT_LIMIT_KNEE_WIDTH: f32 = 0.05;
const UNIT_DBFS_CEILING: f32 = 1.0;

#[inline]
fn soft_limit_unit_dbfs(sample: f32) -> f32 {
    if !sample.is_finite() {
        return 0.0;
    }
    let abs_x = sample.abs();
    if abs_x <= SOFT_LIMIT_KNEE_THRESHOLD {
        sample
    } else {
        let excess = (abs_x - SOFT_LIMIT_KNEE_THRESHOLD) / SOFT_LIMIT_KNEE_WIDTH;
        let limited = SOFT_LIMIT_KNEE_THRESHOLD + SOFT_LIMIT_KNEE_WIDTH * libm::tanhf(excess);
        libm::copysignf(limited.min(UNIT_DBFS_CEILING), sample)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TapeMotionMode {
    Bypass,
    Stopping,
    SpinningUp,
    Recovering,
}

#[derive(Debug, Clone, Copy, Default)]
struct StereoSvfState {
    ic1_l: f32,
    ic2_l: f32,
    ic1_r: f32,
    ic2_r: f32,
}

impl StereoSvfState {
    #[inline]
    fn process_lp(&mut self, l: f32, r: f32, g: f32, k: f32) -> (f32, f32) {
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;

        let v3_l = l - self.ic2_l;
        let v1_l = a1 * self.ic1_l + a2 * v3_l;
        let v2_l = self.ic2_l + a2 * self.ic1_l + a3 * v3_l;
        self.ic1_l = 2.0 * v1_l - self.ic1_l;
        self.ic2_l = 2.0 * v2_l - self.ic2_l;

        let v3_r = r - self.ic2_r;
        let v1_r = a1 * self.ic1_r + a2 * v3_r;
        let v2_r = self.ic2_r + a2 * self.ic1_r + a3 * v3_r;
        self.ic1_r = 2.0 * v1_r - self.ic1_r;
        self.ic2_r = 2.0 * v2_r - self.ic2_r;

        (v2_l, v2_r)
    }

    #[inline]
    fn process_hp(&mut self, l: f32, r: f32, g: f32, k: f32) -> (f32, f32) {
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;

        let v3_l = l - self.ic2_l;
        let v1_l = a1 * self.ic1_l + a2 * v3_l;
        let v2_l = self.ic2_l + a2 * self.ic1_l + a3 * v3_l;
        self.ic1_l = 2.0 * v1_l - self.ic1_l;
        self.ic2_l = 2.0 * v2_l - self.ic2_l;
        let hp_l = l - k * v1_l - v2_l;

        let v3_r = r - self.ic2_r;
        let v1_r = a1 * self.ic1_r + a2 * v3_r;
        let v2_r = self.ic2_r + a2 * self.ic1_r + a3 * v3_r;
        self.ic1_r = 2.0 * v1_r - self.ic1_r;
        self.ic2_r = 2.0 * v2_r - self.ic2_r;
        let hp_r = r - k * v1_r - v2_r;

        (hp_l, hp_r)
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Zero-allocation post-mix Master Punch-In FX DSP processor with pre-allocated stereo stutter
/// ring buffer (`~2.7 s` @ 48 kHz) and independent per-pad hold/release (`M39.7`).
#[derive(Debug, Clone)]
pub struct MasterPunchInFxProcessor {
    sample_rate: f32,
    ring_l: Vec<f32>,
    ring_r: Vec<f32>,
    ring_mask: usize,
    write_pos: usize,
    active_mask: u16,
    pad_intensity: [f32; PUNCH_IN_FX_COUNT],
    last_bpm: f64,
    stutter_start: usize,
    stutter_loop_len: usize,
    stutter_phase: usize,
    stutter_wet: f32,
    tape_mode: TapeMotionMode,
    tape_read_pos: f64,
    tape_rate: f64,
    tape_elapsed: f64,
    tape_duration: f64,
    tape_wet: f32,
    crush_counter: usize,
    crush_hold_l: f32,
    crush_hold_r: f32,
    crush_wet: f32,
    gate_env: f32,
    lp_svf: StereoSvfState,
    lp_wet: f32,
    lp_hz_smoothed: f32,
    lp_k_smoothed: f32,
    hp_svf: StereoSvfState,
    hp_wet: f32,
    hp_hz_smoothed: f32,
    hp_k_smoothed: f32,
    wash_lp_l: f32,
    wash_lp_r: f32,
    wash_wet: f32,
    sub_phase: f64,
    sub_elapsed: f64,
    sub_env: f32,
}

impl MasterPunchInFxProcessor {
    /// Pre-allocates the power-of-two stereo ring buffer off the RT thread for `sample_rate` Hz.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sr = if sample_rate.is_finite() {
            sample_rate.clamp(MIN_PUNCH_SR_HZ, MAX_PUNCH_SR_HZ)
        } else {
            48_000.0
        };
        let raw_frames = libm::ceilf(sr * MIN_RING_SECONDS) as usize;
        let ring_len = raw_frames
            .next_power_of_two()
            .clamp(MIN_RING_FRAMES, MAX_RING_FRAMES);
        Self {
            sample_rate: sr,
            ring_l: vec![0.0_f32; ring_len],
            ring_r: vec![0.0_f32; ring_len],
            ring_mask: ring_len - 1,
            write_pos: 0,
            active_mask: 0,
            pad_intensity: [0.85_f32; PUNCH_IN_FX_COUNT],
            last_bpm: 120.0,
            stutter_start: 0,
            stutter_loop_len: (sr * 0.125) as usize,
            stutter_phase: 0,
            stutter_wet: 0.0,
            tape_mode: TapeMotionMode::Bypass,
            tape_read_pos: 0.0,
            tape_rate: 1.0,
            tape_elapsed: 0.0,
            tape_duration: f64::from(sr) * 0.65,
            tape_wet: 0.0,
            crush_counter: 0,
            crush_hold_l: 0.0,
            crush_hold_r: 0.0,
            crush_wet: 0.0,
            gate_env: 1.0,
            lp_svf: StereoSvfState::default(),
            lp_wet: 0.0,
            lp_hz_smoothed: Self::target_lp_hz(0.85, sr),
            lp_k_smoothed: Self::target_filter_k(0.85),
            hp_svf: StereoSvfState::default(),
            hp_wet: 0.0,
            hp_hz_smoothed: Self::target_hp_hz(0.85, sr),
            hp_k_smoothed: Self::target_filter_k(0.85),
            wash_lp_l: 0.0,
            wash_lp_r: 0.0,
            wash_wet: 0.0,
            sub_phase: 0.0,
            sub_elapsed: 0.0,
            sub_env: 0.0,
        }
    }

    /// Returns the bitmask of currently held pads (`1 << fx.index()`).
    #[must_use]
    pub const fn active_mask(&self) -> u16 {
        self.active_mask
    }

    /// Returns `true` if `fx` is currently held active.
    #[must_use]
    pub const fn is_pad_active(&self, fx: PunchInFxKind) -> bool {
        (self.active_mask & fx.bit()) != 0
    }

    #[inline]
    fn target_lp_hz(amt: f32, sr: f32) -> f32 {
        (200.0 * libm::exp2f((1.0 - amt) * 4.5)).clamp(120.0, sr * 0.42)
    }

    #[inline]
    fn target_hp_hz(amt: f32, sr: f32) -> f32 {
        (160.0 * libm::exp2f(amt * 4.5)).clamp(80.0, sr * 0.42)
    }

    #[inline]
    fn target_filter_k(amt: f32) -> f32 {
        1.0 / (0.707 + 2.2 * amt)
    }

    /// Returns the instantaneous tape playback rate (`1.0` nominal, ramping toward `0.0` on `TapeStop`).
    #[must_use]
    pub const fn current_tape_rate(&self) -> f64 {
        self.tape_rate
    }

    /// Returns `true` if any pad is active or smoothly releasing.
    #[must_use]
    pub fn is_engaged_or_releasing(&self) -> bool {
        self.active_mask != 0
            || self.stutter_wet > 1.0e-4
            || self.tape_wet > 1.0e-4
            || self.crush_wet > 1.0e-4
            || self.lp_wet > 1.0e-4
            || self.hp_wet > 1.0e-4
            || self.wash_wet > 1.0e-4
            || self.sub_env > 1.0e-4
            || (1.0 - self.gate_env).abs() > 1.0e-4
    }

    /// Resets all ring buffers, filters, and active pads cleanly (0 allocations).
    pub fn reset(&mut self) {
        self.ring_l.fill(0.0);
        self.ring_r.fill(0.0);
        self.write_pos = 0;
        self.active_mask = 0;
        self.stutter_phase = 0;
        self.stutter_wet = 0.0;
        self.tape_mode = TapeMotionMode::Bypass;
        self.tape_rate = 1.0;
        self.tape_wet = 0.0;
        self.crush_counter = 0;
        self.crush_wet = 0.0;
        self.gate_env = 1.0;
        self.lp_svf.reset();
        self.lp_wet = 0.0;
        self.lp_hz_smoothed = Self::target_lp_hz(
            self.pad_intensity[PunchInFxKind::DjFilterLp.index()],
            self.sample_rate,
        );
        self.lp_k_smoothed =
            Self::target_filter_k(self.pad_intensity[PunchInFxKind::DjFilterLp.index()]);
        self.hp_svf.reset();
        self.hp_wet = 0.0;
        self.hp_hz_smoothed = Self::target_hp_hz(
            self.pad_intensity[PunchInFxKind::DjFilterHp.index()],
            self.sample_rate,
        );
        self.hp_k_smoothed =
            Self::target_filter_k(self.pad_intensity[PunchInFxKind::DjFilterHp.index()]);
        self.wash_lp_l = 0.0;
        self.wash_lp_r = 0.0;
        self.wash_wet = 0.0;
        self.sub_env = 0.0;
    }

    /// Independently engages or releases a single punch-in FX pad without disturbing any other
    /// held pads (`0` heap allocations).
    pub fn set_pad(&mut self, fx: PunchInFxKind, active: bool, intensity: f32) {
        let idx = fx.index();
        let bit = fx.bit();
        let was_active = (self.active_mask & bit) != 0;
        let clamped_amt = if intensity.is_finite() {
            intensity.clamp(0.05, 1.0)
        } else {
            0.85
        };
        self.pad_intensity[idx] = clamped_amt;

        if active {
            self.active_mask |= bit;
            if !was_active {
                self.on_pad_engaged(fx, clamped_amt);
            }
        } else {
            self.active_mask &= !bit;
            if was_active {
                self.on_pad_released(fx);
            }
        }
    }

    /// Releases all currently held pads independently and cleanly.
    pub fn clear_all_pads(&mut self) {
        for fx in PunchInFxKind::ALL {
            if self.is_pad_active(fx) {
                self.set_pad(fx, false, self.pad_intensity[fx.index()]);
            }
        }
    }

    fn on_pad_engaged(&mut self, fx: PunchInFxKind, amt: f32) {
        let bpm = self.last_bpm.max(MIN_PUNCH_BPM);
        let beat_samples = (60.0 / bpm) * f64::from(self.sample_rate);
        let max_slice = self.ring_l.len() / 2;

        match fx {
            PunchInFxKind::Stutter16 | PunchInFxKind::Stutter32 | PunchInFxKind::Freeze => {
                let div_beats = match fx {
                    PunchInFxKind::Stutter32 => 0.125,
                    PunchInFxKind::Freeze => 0.5,
                    _ => 0.25,
                };
                let loop_len =
                    (libm::round(beat_samples * div_beats) as usize).clamp(64, max_slice);
                self.stutter_loop_len = loop_len;
                self.stutter_start = self.write_pos.wrapping_sub(loop_len) & self.ring_mask;
                self.stutter_phase = 0;
            }
            PunchInFxKind::TapeStop => {
                self.tape_mode = TapeMotionMode::Stopping;
                let back_offset = ((self.sample_rate * 0.010) as usize).min(max_slice);
                self.tape_read_pos =
                    (self.write_pos.wrapping_sub(back_offset) & self.ring_mask) as f64;
                self.tape_rate = 1.0;
                self.tape_elapsed = 0.0;
                self.tape_duration = (beat_samples * 1.5 * f64::from(1.25 - 0.70 * amt)).clamp(
                    f64::from(self.sample_rate) * 0.18,
                    f64::from(self.sample_rate) * 1.6,
                );
            }
            PunchInFxKind::SpinUp => {
                self.tape_mode = TapeMotionMode::SpinningUp;
                let back_offset = ((self.sample_rate * 0.25) as usize).min(max_slice);
                self.tape_read_pos =
                    (self.write_pos.wrapping_sub(back_offset) & self.ring_mask) as f64;
                self.tape_rate = 0.25;
                self.tape_elapsed = 0.0;
                self.tape_duration = (beat_samples * 1.5 * f64::from(1.25 - 0.65 * amt)).clamp(
                    f64::from(self.sample_rate) * 0.18,
                    f64::from(self.sample_rate) * 1.5,
                );
            }
            PunchInFxKind::SubDrop => {
                self.sub_elapsed = 0.0;
                self.sub_phase = 0.0;
            }
            PunchInFxKind::BitCrush => {
                self.crush_counter = 0;
            }
            PunchInFxKind::DjFilterLp => {
                if self.lp_wet <= 1.0e-5 {
                    self.lp_hz_smoothed = Self::target_lp_hz(amt, self.sample_rate);
                    self.lp_k_smoothed = Self::target_filter_k(amt);
                }
            }
            PunchInFxKind::DjFilterHp => {
                if self.hp_wet <= 1.0e-5 {
                    self.hp_hz_smoothed = Self::target_hp_hz(amt, self.sample_rate);
                    self.hp_k_smoothed = Self::target_filter_k(amt);
                }
            }
            PunchInFxKind::SpaceWash | PunchInFxKind::RhythmicGate => {}
        }
    }

    fn on_pad_released(&mut self, fx: PunchInFxKind) {
        match fx {
            PunchInFxKind::TapeStop | PunchInFxKind::SpinUp => {
                if !self.is_pad_active(PunchInFxKind::TapeStop)
                    && !self.is_pad_active(PunchInFxKind::SpinUp)
                {
                    self.tape_mode = TapeMotionMode::Recovering;
                }
            }
            PunchInFxKind::Stutter16 | PunchInFxKind::Stutter32 | PunchInFxKind::Freeze => {
                for other in [
                    PunchInFxKind::Stutter32,
                    PunchInFxKind::Stutter16,
                    PunchInFxKind::Freeze,
                ] {
                    if self.is_pad_active(other) {
                        self.on_pad_engaged(other, self.pad_intensity[other.index()]);
                        break;
                    }
                }
            }
            _ => {}
        }
    }

    #[inline]
    fn read_ring_interp(&self, pos: f64) -> (f32, f32) {
        let len_f = self.ring_l.len() as f64;
        let wrapped = pos - libm::floor(pos / len_f) * len_f;
        let i0 = (wrapped as usize) & self.ring_mask;
        let i1 = (i0 + 1) & self.ring_mask;
        let frac = (wrapped - libm::floor(wrapped)) as f32;
        let l = self.ring_l[i0] + (self.ring_l[i1] - self.ring_l[i0]) * frac;
        let r = self.ring_r[i0] + (self.ring_r[i1] - self.ring_r[i0]) * frac;
        (l, r)
    }

    /// Processes a stereo master audio block in-place with **0 heap allocations**.
    pub fn process_stereo(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        bpm: f64,
        current_beat: f64,
    ) {
        let frames = left.len().min(right.len());
        if frames == 0 {
            return;
        }
        let safe_bpm = if bpm.is_finite() && bpm >= MIN_PUNCH_BPM {
            bpm
        } else {
            120.0
        };
        self.last_bpm = safe_bpm;

        let sr = self.sample_rate;
        let sr_f64 = f64::from(sr);
        let mask = self.ring_mask;
        let mut stutter_intensity = 0.0_f32;
        for st_fx in [
            PunchInFxKind::Stutter32,
            PunchInFxKind::Stutter16,
            PunchInFxKind::Freeze,
        ] {
            if self.is_pad_active(st_fx) {
                stutter_intensity = stutter_intensity.max(self.pad_intensity[st_fx.index()]);
            }
        }
        let stutter_active = stutter_intensity > 0.0;
        let tape_active = self.is_pad_active(PunchInFxKind::TapeStop)
            || self.is_pad_active(PunchInFxKind::SpinUp);
        let wash_active = self.is_pad_active(PunchInFxKind::SpaceWash);
        let crush_active = self.is_pad_active(PunchInFxKind::BitCrush);
        let lp_active = self.is_pad_active(PunchInFxKind::DjFilterLp);
        let hp_active = self.is_pad_active(PunchInFxKind::DjFilterHp);
        let gate_active = self.is_pad_active(PunchInFxKind::RhythmicGate);
        let sub_active = self.is_pad_active(PunchInFxKind::SubDrop);

        let ramp_step = (1.0 / (SMOOTH_RAMP_SECS * sr)).clamp(0.0005, 0.25);
        let tape_recover_step = (1.0 / (TAPE_RECOVER_SECS * sr)).clamp(0.0001, 0.05);
        let gate_coeff = 1.0 - libm::expf(-1.0 / (GATE_ENV_SECS * sr).max(1.0));
        let filter_smooth_coeff =
            1.0 - libm::expf(-1.0 / (FILTER_CUTOFF_SMOOTH_SECS * sr).max(1.0));
        let beats_per_sample = (safe_bpm / 60.0) / sr_f64;

        let lp_amt = self.pad_intensity[PunchInFxKind::DjFilterLp.index()];
        let target_lp_hz = Self::target_lp_hz(lp_amt, sr);
        let target_lp_k = Self::target_filter_k(lp_amt);

        let hp_amt = self.pad_intensity[PunchInFxKind::DjFilterHp.index()];
        let target_hp_hz = Self::target_hp_hz(hp_amt, sr);
        let target_hp_k = Self::target_filter_k(hp_amt);

        let crush_amt = self.pad_intensity[PunchInFxKind::BitCrush.index()];
        let crush_bits = (11.0 - crush_amt * 8.0).clamp(2.5, 11.0);
        let crush_levels = libm::exp2f(crush_bits - 1.0);
        let crush_step = (libm::roundf(1.0 + crush_amt * 14.0) as usize).max(1);

        let gate_amt = self.pad_intensity[PunchInFxKind::RhythmicGate.index()];
        let gate_duty = (0.52 - 0.26 * gate_amt).clamp(0.18, 0.58);
        let gate_floor = (1.0 - 0.96 * gate_amt).clamp(0.02, 0.45);

        let wash_amt = self.pad_intensity[PunchInFxKind::SpaceWash.index()];
        let wash_delay_l = ((60.0 / safe_bpm) * 0.75 * sr_f64)
            .round()
            .clamp(64.0, (self.ring_l.len() / 2) as f64) as usize;
        let wash_delay_r = ((60.0 / safe_bpm) * 0.50 * sr_f64)
            .round()
            .clamp(64.0, (self.ring_l.len() / 2) as f64) as usize;

        let sub_amt = self.pad_intensity[PunchInFxKind::SubDrop.index()];
        let xfade_len =
            ((STUTTER_DECLICK_SECS * sr) as usize).clamp(16, (self.stutter_loop_len / 4).max(16));

        for i in 0..frames {
            let dry_l = if left[i].is_finite() { left[i] } else { 0.0 };
            let dry_r = if right[i].is_finite() { right[i] } else { 0.0 };

            if !stutter_active {
                self.ring_l[self.write_pos] = dry_l;
                self.ring_r[self.write_pos] = dry_r;
                self.write_pos = (self.write_pos + 1) & mask;
            }

            let mut sig_l = dry_l;
            let mut sig_r = dry_r;

            let stutter_target = if stutter_active {
                stutter_intensity
            } else {
                0.0
            };
            if stutter_target > self.stutter_wet {
                self.stutter_wet = (self.stutter_wet + ramp_step).min(stutter_target);
            } else if stutter_target < self.stutter_wet {
                self.stutter_wet = (self.stutter_wet - ramp_step).max(stutter_target);
            }
            if self.stutter_wet > 1.0e-5 {
                let loop_len = self.stutter_loop_len.max(64);
                let p = self.stutter_phase % loop_len;
                let cur_idx = (self.stutter_start + p) & mask;
                let mut st_l = self.ring_l[cur_idx];
                let mut st_r = self.ring_r[cur_idx];
                let xfade_start = loop_len.saturating_sub(xfade_len);
                if p >= xfade_start && xfade_len > 0 {
                    let k = p - xfade_start;
                    let w = (k as f32) / (xfade_len as f32);
                    let wrap_idx = (self.stutter_start + k) & mask;
                    st_l = st_l * (1.0 - w) + self.ring_l[wrap_idx] * w;
                    st_r = st_r * (1.0 - w) + self.ring_r[wrap_idx] * w;
                }
                self.stutter_phase = (p + 1) % loop_len;
                let w = self.stutter_wet;
                sig_l = sig_l * (1.0 - w) + st_l * w;
                sig_r = sig_r * (1.0 - w) + st_r * w;
            }

            match self.tape_mode {
                TapeMotionMode::Stopping => {
                    self.tape_wet = (self.tape_wet + ramp_step).min(1.0);
                    self.tape_elapsed += 1.0;
                    let u = (self.tape_elapsed / self.tape_duration.max(1.0)).clamp(0.0, 1.0);
                    self.tape_rate = (1.0 - u) * (1.0 - u);
                    let (mut tp_l, mut tp_r) = self.read_ring_interp(self.tape_read_pos);
                    self.tape_read_pos += self.tape_rate;
                    if u > 0.88 {
                        let fade = ((1.0 - u) / 0.12).clamp(0.0, 1.0) as f32;
                        tp_l *= fade;
                        tp_r *= fade;
                    }
                    let w = self.tape_wet;
                    sig_l = sig_l * (1.0 - w) + tp_l * w;
                    sig_r = sig_r * (1.0 - w) + tp_r * w;
                }
                TapeMotionMode::SpinningUp => {
                    self.tape_wet = (self.tape_wet + ramp_step).min(1.0);
                    self.tape_elapsed += 1.0;
                    let u = (self.tape_elapsed / self.tape_duration.max(1.0)).clamp(0.0, 1.0);
                    self.tape_rate = 0.25 + 0.75 * (u * u);
                    let (tp_l, tp_r) = self.read_ring_interp(self.tape_read_pos);
                    self.tape_read_pos += self.tape_rate;
                    let w = self.tape_wet;
                    sig_l = sig_l * (1.0 - w) + tp_l * w;
                    sig_r = sig_r * (1.0 - w) + tp_r * w;
                }
                TapeMotionMode::Recovering => {
                    self.tape_rate = (self.tape_rate + f64::from(tape_recover_step)).min(1.0);
                    self.tape_wet = (self.tape_wet - tape_recover_step).max(0.0);
                    if self.tape_wet > 1.0e-5 {
                        let (tp_l, tp_r) = self.read_ring_interp(self.tape_read_pos);
                        self.tape_read_pos += self.tape_rate;
                        let w = self.tape_wet;
                        sig_l = sig_l * (1.0 - w) + tp_l * w;
                        sig_r = sig_r * (1.0 - w) + tp_r * w;
                    } else if !tape_active {
                        self.tape_mode = TapeMotionMode::Bypass;
                    }
                }
                TapeMotionMode::Bypass => {}
            }

            let wash_target = if wash_active { wash_amt * 0.72 } else { 0.0 };
            if wash_target > self.wash_wet {
                self.wash_wet = (self.wash_wet + ramp_step).min(wash_target);
            } else {
                self.wash_wet = (self.wash_wet - ramp_step * 0.5).max(wash_target);
            }
            if self.wash_wet > 1.0e-5 {
                let tap_l = self.ring_l[self.write_pos.wrapping_sub(wash_delay_l) & mask];
                let tap_r = self.ring_r[self.write_pos.wrapping_sub(wash_delay_r) & mask];
                self.wash_lp_l += 0.22 * (tap_l - self.wash_lp_l);
                self.wash_lp_r += 0.22 * (tap_r - self.wash_lp_r);
                sig_l += self.wash_lp_l * self.wash_wet;
                sig_r += self.wash_lp_r * self.wash_wet;
            }

            let crush_target = if crush_active { 1.0 } else { 0.0 };
            if crush_target > self.crush_wet {
                self.crush_wet = (self.crush_wet + ramp_step).min(1.0);
            } else if crush_target < self.crush_wet {
                self.crush_wet = (self.crush_wet - ramp_step).max(0.0);
            }
            if self.crush_wet > 1.0e-5 {
                if self.crush_counter == 0 {
                    self.crush_hold_l = libm::roundf(sig_l * crush_levels) / crush_levels;
                    self.crush_hold_r = libm::roundf(sig_r * crush_levels) / crush_levels;
                }
                self.crush_counter = (self.crush_counter + 1) % crush_step;
                let w = self.crush_wet;
                sig_l = sig_l * (1.0 - w) + self.crush_hold_l * w;
                sig_r = sig_r * (1.0 - w) + self.crush_hold_r * w;
            }

            let lp_target = if lp_active { 1.0 } else { 0.0 };
            if lp_target > self.lp_wet {
                self.lp_wet = (self.lp_wet + ramp_step).min(1.0);
            } else if lp_target < self.lp_wet {
                self.lp_wet = (self.lp_wet - ramp_step).max(0.0);
            }
            if self.lp_wet > 1.0e-5 {
                self.lp_hz_smoothed += filter_smooth_coeff * (target_lp_hz - self.lp_hz_smoothed);
                self.lp_k_smoothed += filter_smooth_coeff * (target_lp_k - self.lp_k_smoothed);
                let lp_g = libm::tanf(core::f32::consts::PI * self.lp_hz_smoothed / sr);
                let (fl, fr) = self
                    .lp_svf
                    .process_lp(sig_l, sig_r, lp_g, self.lp_k_smoothed);
                let w = self.lp_wet;
                sig_l = sig_l * (1.0 - w) + fl * w;
                sig_r = sig_r * (1.0 - w) + fr * w;
            }

            let hp_target = if hp_active { 1.0 } else { 0.0 };
            if hp_target > self.hp_wet {
                self.hp_wet = (self.hp_wet + ramp_step).min(1.0);
            } else if hp_target < self.hp_wet {
                self.hp_wet = (self.hp_wet - ramp_step).max(0.0);
            }
            if self.hp_wet > 1.0e-5 {
                self.hp_hz_smoothed += filter_smooth_coeff * (target_hp_hz - self.hp_hz_smoothed);
                self.hp_k_smoothed += filter_smooth_coeff * (target_hp_k - self.hp_k_smoothed);
                let hp_g = libm::tanf(core::f32::consts::PI * self.hp_hz_smoothed / sr);
                let (fl, fr) = self
                    .hp_svf
                    .process_hp(sig_l, sig_r, hp_g, self.hp_k_smoothed);
                let w = self.hp_wet;
                sig_l = sig_l * (1.0 - w) + fl * w;
                sig_r = sig_r * (1.0 - w) + fr * w;
            }

            let gate_target = if gate_active {
                let sample_beat = current_beat + (i as f64) * beats_per_sample;
                let step_phase = (sample_beat * 4.0) - libm::floor(sample_beat * 4.0);
                if step_phase < f64::from(gate_duty) {
                    1.0
                } else {
                    gate_floor
                }
            } else {
                1.0
            };
            self.gate_env += gate_coeff * (gate_target - self.gate_env);
            sig_l *= self.gate_env;
            sig_r *= self.gate_env;

            let sub_target = if sub_active { sub_amt * 0.55 } else { 0.0 };
            if sub_target > self.sub_env {
                self.sub_env = (self.sub_env + ramp_step).min(sub_target);
            } else {
                self.sub_env = (self.sub_env - ramp_step * 0.5).max(sub_target);
            }
            if self.sub_env > 1.0e-5 {
                self.sub_elapsed += 1.0;
                let drop_u = (self.sub_elapsed / (sr_f64 * 0.9)).clamp(0.0, 1.0);
                let freq = 90.0 * libm::exp2(-1.49185 * drop_u);
                self.sub_phase += (core::f64::consts::TAU * freq) / sr_f64;
                if self.sub_phase > core::f64::consts::TAU {
                    self.sub_phase -= core::f64::consts::TAU;
                }
                let sub_s = (libm::sin(self.sub_phase) as f32) * self.sub_env;
                sig_l += sub_s;
                sig_r += sub_s;
            }

            left[i] = soft_limit_unit_dbfs(sig_l);
            right[i] = soft_limit_unit_dbfs(sig_r);
        }
    }
}
