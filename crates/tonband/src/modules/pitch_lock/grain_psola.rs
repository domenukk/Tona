//! Glottal-epoch-locked formant-preserving dual-grain TD-PSOLA engine, unvoiced sibilant
//! dry-bypass detector, and MIDI state helpers for [`super::PitchLockNode`] (`no_std`, zero RT allocs).

use super::{MAX_ACTIVE_MIDI_NOTES, MAX_WINDOW_MS, PitchLockNode, PitchLockState};
use crate::{
    events::{MidiEvent, TimedMidiEvent},
    fast_math::{FastMathExt, ext::MissingFloatExt, semitone_ratio},
    graph::GraphMessage,
};

/// Minimum tracked fundamental frequency in Hz (`55 Hz`, `A1`).
const MIN_EPOCH_F0_HZ: f32 = 55.0;
/// Maximum tracked fundamental frequency in Hz (`1,100 Hz`, `C#6`).
const MAX_EPOCH_F0_HZ: f32 = 1_100.0;
/// Safety margin in samples between `write_pos` and maximum grain read index.
const CAUSAL_GUARD_SAMPLES: f32 = 24.0;
/// Maximum fraction of ring-buffer capacity used as nominal lookback (`200 ms * 0.75 = 150 ms`).
const MAX_RING_LOOKBACK_FRAC: f32 = 0.75;
/// Search half-width (`0.38 * T_src`) when tracking a glottal peak from `prev_epoch_abs`.
const TRACKED_EPOCH_SEARCH_FRAC: f32 = 0.38;
/// Search half-width (`0.54 * T_src`) when acquiring a fresh glottal peak.
const FRESH_EPOCH_SEARCH_FRAC: f32 = 0.54;
/// Maximum drift (`0.62 * T_src`) from `nominal_center` before re-anchoring `prev_epoch_abs`.
const MAX_EPOCH_DRIFT_FRAC: f32 = 0.62;
/// Maximum source impulse half-width (`0.94 * T_src`) preventing adjacent-pulse double-reading on downward shifts.
const MAX_SOURCE_IMPULSE_FRAC: f32 = 0.94;
/// Maximum RMS makeup gain (`1.42`, `+3.0 dB`) applied when downward shifts narrow the impulse duty cycle.
const MAX_DOWNWARD_MAKEUP_GAIN: f32 = 1.42;
/// Minimum RMS attenuation floor (`0.68`) when upward shifts overlap tighter pitch periods.
const MIN_UPWARD_LEVEL_COMP: f32 = 0.68;
/// Minimum zero-crossing frequency (`1,450 Hz`) classifying non-pitched frames as unvoiced frication.
const UNVOICED_FRICATIVE_ZCR_HZ: f32 = 1_450.0;
/// Hard zero-crossing frequency (`3,000 Hz`) classifying high-frequency sibilants as unvoiced.
const HARD_SIBILANT_ZCR_HZ: f32 = 3_000.0;
/// One-pole time constant (`8 ms`) smoothing `epoch_phase_offset` toward `epoch_phase_target`.
const EPOCH_PHASE_SMOOTH_TAU_SECS: f32 = 0.008;
/// Denormal flush floor (`1e-20`) for `epoch_phase_offset` one-pole convergence.
const EPOCH_PHASE_DENORMAL_FLOOR: f32 = 1.0e-20;
/// Mild parabolic center-proximity bias preventing equal-height adjacent peak ping-ponging.
const EPOCH_CENTER_PROXIMITY_BIAS: f32 = 0.08;
/// Minimum sanitized sample rate (Hz) for epoch-phase smoothing.
const MIN_EPOCH_SMOOTH_SR_HZ: f32 = 8_000.0;

/// Boxed lead and chord-harmony glottal-epoch voice bank keeping `PitchLockNode` `<= 1,024 B`.
#[derive(Debug, Clone)]
pub(super) struct EpochVoiceBank {
    pub(super) lead: EpochGrainVoice,
    pub(super) harmony: [EpochGrainVoice; super::MAX_HARMONY_VOICES],
    pub(super) yin_scratch: super::yin_and_scales::YinFftScratch,
}

impl EpochVoiceBank {
    #[must_use]
    pub(super) fn new_boxed() -> alloc::boxed::Box<Self> {
        alloc::boxed::Box::new(Self {
            lead: EpochGrainVoice::new_with_phase(0.0),
            harmony: [
                EpochGrainVoice::new_with_phase(0.0),
                EpochGrainVoice::new_with_phase(0.25),
                EpochGrainVoice::new_with_phase(0.50),
                EpochGrainVoice::new_with_phase(0.75),
            ],
            yin_scratch: super::yin_and_scales::YinFftScratch::new_preallocated(),
        })
    }

    pub(super) fn reset(&mut self) {
        self.lead.reset(0.0);
        for (idx, voice) in self.harmony.iter_mut().enumerate() {
            voice.reset((idx as f32) * 0.25);
        }
        self.yin_scratch.clear();
    }
}

/// Cached period & window parameters avoiding redundant per-sample divisions, `exp2`, and `sqrt`.
#[derive(Debug, Clone, Copy)]
struct CachedEpochPeriod {
    sr: f32,
    wp_hz: f32,
    shift_st: f32,
    target_delay: f32,
    r_formant: f32,
    frames_cap: usize,
    t_src: f32,
    t_dst: f32,
    phi_inc: f32,
    nominal_delay: f32,
    h_sup: f32,
    pi_over_h_sup: f32,
    level_scale: f32,
    complementary_hann: bool,
}

impl CachedEpochPeriod {
    const fn empty() -> Self {
        Self {
            sr: 0.0,
            wp_hz: -1.0,
            shift_st: 0.0,
            target_delay: 0.0,
            r_formant: 1.0,
            frames_cap: 0,
            t_src: 200.0,
            t_dst: 200.0,
            phi_inc: 0.0025,
            nominal_delay: 1500.0,
            h_sup: 200.0,
            pi_over_h_sup: 0.0157,
            level_scale: 1.0,
            complementary_hann: true,
        }
    }
}

/// Fixed-size, zero-allocation glottal-epoch-locked TD-PSOLA voice state.
#[derive(Debug, Clone, Copy)]
pub(super) struct EpochGrainVoice {
    /// Master dual-grain cycle phase in `[0.0, 1.0)` (advances by `1 / (2 * T_dst)` per sample).
    phi: f32,
    /// Unwrapped absolute source frame anchors for Grain `0` (`phi`) and Grain `1` (`phi + 0.5`).
    anchors_abs: [f64; 2],
    /// Unwrapped absolute source frame of the most recently locked glottal peak.
    prev_epoch_abs: f64,
    /// Smoothed sub-period offset `ep - nominal_center` aligning parallel dry/wet phase on `0 < mix < 1`.
    epoch_phase_offset: f32,
    /// Target sub-period offset updated on grain wraps and tracked via an `8 ms` 1-pole filter.
    epoch_phase_target: f32,
    /// Whether `anchors_abs` and `prev_epoch_abs` have been seeded.
    initialized: bool,
    /// Cached period & window parameters reused while pitch/shift smoothers move `< 0.05` cents.
    period_cache: CachedEpochPeriod,
}

impl Default for EpochGrainVoice {
    fn default() -> Self {
        Self::new_with_phase(0.0)
    }
}

/// Per-sample input context passed to [`EpochGrainVoice::step_frame`].
#[derive(Debug, Clone, Copy)]
pub(super) struct EpochStepParams<'a> {
    pub delay_buffer: &'a [f32],
    pub channels: usize,
    pub frames_cap: usize,
    pub total_written: u64,
    pub total_written_rem: usize,
    pub sample_rate: f32,
    pub window_pitch_hz: f32,
    pub shift_semitones: f32,
    pub r_formant: f32,
    pub formant_shift_zero: bool,
    pub pdc_delay_frames: f32,
    pub ensemble_offset_samples: f32,
}

impl EpochGrainVoice {
    #[must_use]
    pub(super) const fn new_with_phase(initial_phi: f32) -> Self {
        Self {
            phi: initial_phi,
            anchors_abs: [0.0; 2],
            prev_epoch_abs: 0.0,
            epoch_phase_offset: 0.0,
            epoch_phase_target: 0.0,
            initialized: false,
            period_cache: CachedEpochPeriod::empty(),
        }
    }

    pub(super) const fn reset(&mut self, initial_phi: f32) {
        self.phi = initial_phi;
        self.anchors_abs = [0.0; 2];
        self.prev_epoch_abs = 0.0;
        self.epoch_phase_offset = 0.0;
        self.epoch_phase_target = 0.0;
        self.initialized = false;
        self.period_cache = CachedEpochPeriod::empty();
    }

    #[inline]
    fn resolve_period_params(
        &mut self,
        frames_cap: usize,
        sample_rate: f32,
        window_pitch_hz: f32,
        clamped_shift: f32,
        target_total_delay: f32,
        r_formant: f32,
    ) -> CachedEpochPeriod {
        let c = self.period_cache;
        if c.frames_cap == frames_cap
            && (c.sr - sample_rate).abs() <= 0.5
            && (c.wp_hz - window_pitch_hz).abs() <= 0.02
            && (c.shift_st - clamped_shift).abs() <= 5.0e-4
            && (c.target_delay - target_total_delay).abs() <= 1.0e-3
            && (c.r_formant - r_formant).abs() <= 1.0e-5
        {
            return c;
        }
        let eff_f0 = if window_pitch_hz > 40.0 {
            window_pitch_hz.clamp(MIN_EPOCH_F0_HZ, MAX_EPOCH_F0_HZ)
        } else {
            220.0
        };
        let max_period = ((frames_cap as f32) * MAX_RING_LOOKBACK_FRAC).max(64.0);
        let t_src = (sample_rate / eff_f0).clamp(24.0, max_period);
        let r_pitch = if clamped_shift.abs() < 1.0e-6 {
            1.0
        } else {
            semitone_ratio(clamped_shift)
        };
        let min_causal_nom = 0.56 * t_src + CAUSAL_GUARD_SAMPLES;
        let max_t_dst = (target_total_delay - min_causal_nom)
            .max(20.0)
            .min(max_period);
        let t_dst = (t_src / r_pitch).clamp(20.0, max_t_dst);
        let phi_inc = 1.0 / (2.0 * t_dst);
        let nominal_delay = (target_total_delay - t_dst)
            .clamp(min_causal_nom, (frames_cap as f32) * MAX_RING_LOOKBACK_FRAC);
        let h_sup = t_dst.min(MAX_SOURCE_IMPULSE_FRAC * t_src / r_formant.max(0.25));
        let complementary_hann = (h_sup - t_dst).abs() <= 1.0e-4;
        let pi_over_h_sup = if h_sup > 1.0e-4 {
            core::f32::consts::PI / h_sup
        } else {
            0.0
        };
        let level_scale = if h_sup < t_dst {
            (t_dst / h_sup.max(1.0))
                .fast_sqrt()
                .min(MAX_DOWNWARD_MAKEUP_GAIN)
        } else if t_dst < t_src {
            (t_dst / t_src)
                .fast_sqrt()
                .clamp(MIN_UPWARD_LEVEL_COMP, 1.0)
        } else {
            1.0
        };
        let updated = CachedEpochPeriod {
            sr: sample_rate,
            wp_hz: window_pitch_hz,
            shift_st: clamped_shift,
            target_delay: target_total_delay,
            r_formant,
            frames_cap,
            t_src,
            t_dst,
            phi_inc,
            nominal_delay,
            h_sup,
            pi_over_h_sup,
            level_scale,
            complementary_hann,
        };
        self.period_cache = updated;
        updated
    }

    /// Advances the dual-grain epoch-locked state by 1 sample (called once per frame across channels).
    #[inline]
    pub(super) fn step_frame(&mut self, p: &EpochStepParams<'_>) -> EpochGrainFrame {
        let delay_buffer = p.delay_buffer;
        let channels = p.channels;
        let frames_cap = p.frames_cap.max(1);
        let total_written = p.total_written;
        let tw_rem = p.total_written_rem;
        let window_pitch_hz = p.window_pitch_hz;
        let r_formant = p.r_formant;
        let clamped_shift = p.shift_semitones.clamp(-24.0, 24.0);
        let target_total_delay = p.pdc_delay_frames + p.ensemble_offset_samples;
        let cp = self.resolve_period_params(
            frames_cap,
            p.sample_rate,
            window_pitch_hz,
            clamped_shift,
            target_total_delay,
            r_formant,
        );
        let t_src = cp.t_src;
        let t_dst = cp.t_dst;

        let tw_f64 = (total_written as i64) as f64;
        let cur_write_abs = (tw_f64 - 1.0).max(0.0);
        let nominal_center = cur_write_abs - f64::from(cp.nominal_delay);

        if !self.initialized {
            if window_pitch_hz > 40.0 {
                let init_ep = find_glottal_epoch_peak(
                    delay_buffer,
                    channels,
                    frames_cap,
                    total_written,
                    nominal_center,
                    None,
                    t_src,
                );
                let init_off = ((init_ep - nominal_center) as f32).clamp(-t_src, t_src);
                self.anchors_abs = [init_ep, init_ep - f64::from(t_dst)];
                self.prev_epoch_abs = init_ep;
                self.epoch_phase_offset = init_off;
                self.epoch_phase_target = init_off;
            } else {
                self.anchors_abs = [nominal_center, nominal_center - f64::from(t_dst)];
                self.prev_epoch_abs = nominal_center;
                self.epoch_phase_offset = 0.0;
                self.epoch_phase_target = 0.0;
            }
            self.initialized = true;
        }

        let prev_phi = self.phi;
        let mut next_phi = prev_phi + cp.phi_inc;
        let wrap0 = next_phi >= 1.0;
        if wrap0 {
            next_phi -= 1.0;
            if next_phi >= 1.0 {
                next_phi -= MissingFloatExt::floor(next_phi);
            }
        }
        let wrap1 = prev_phi < 0.5 && next_phi >= 0.5;
        self.phi = next_phi;

        if window_pitch_hz > 40.0 {
            if wrap0 {
                let ep = find_glottal_epoch_peak(
                    delay_buffer,
                    channels,
                    frames_cap,
                    total_written,
                    nominal_center,
                    Some(self.prev_epoch_abs),
                    t_src,
                );
                self.anchors_abs[0] = ep;
                self.prev_epoch_abs = ep;
                self.epoch_phase_target = ((ep - nominal_center) as f32).clamp(-t_src, t_src);
            }
            if wrap1 {
                let ep = find_glottal_epoch_peak(
                    delay_buffer,
                    channels,
                    frames_cap,
                    total_written,
                    nominal_center,
                    Some(self.prev_epoch_abs),
                    t_src,
                );
                self.anchors_abs[1] = ep;
                self.prev_epoch_abs = ep;
                self.epoch_phase_target = ((ep - nominal_center) as f32).clamp(-t_src, t_src);
            }
        } else {
            if wrap0 {
                self.anchors_abs[0] = nominal_center;
            }
            if wrap1 {
                self.anchors_abs[1] = nominal_center;
            }
            self.prev_epoch_abs = nominal_center;
            self.epoch_phase_target = 0.0;
        }

        // Continuously smooth `epoch_phase_offset -> epoch_phase_target` (`tau = 8 ms`) so
        // `dry_pos_abs` never steps abruptly at grain wraps during parallel `0 < mix < 1` blends.
        let smooth_sr = p.sample_rate.max(MIN_EPOCH_SMOOTH_SR_HZ);
        let phase_alpha =
            (1.0 - libm::expf(-1.0 / (EPOCH_PHASE_SMOOTH_TAU_SECS * smooth_sr))).clamp(1.0e-5, 1.0);
        let phase_delta = self.epoch_phase_target - self.epoch_phase_offset;
        if phase_delta.abs() < EPOCH_PHASE_DENORMAL_FLOOR {
            self.epoch_phase_offset = self.epoch_phase_target;
        } else {
            self.epoch_phase_offset += phase_alpha * phase_delta;
        }
        if self.epoch_phase_offset.abs() < EPOCH_PHASE_DENORMAL_FLOOR {
            self.epoch_phase_offset = 0.0;
        }

        let u0 = self.phi;
        let u1 = if u0 < 0.5 { u0 + 0.5 } else { u0 - 0.5 };
        let two_t_dst = 2.0 * t_dst;
        let tau0 = (u0 - 0.5) * two_t_dst;
        let tau1 = (u1 - 0.5) * two_t_dst;

        let (w0, w1) = if cp.complementary_hann {
            let w = 0.5 * (1.0 - crate::fast_math::trig::fast_cos(core::f32::consts::TAU * u0));
            (w, 1.0 - w)
        } else {
            (
                raised_cosine_with_inv(tau0, cp.h_sup, cp.pi_over_h_sup),
                raised_cosine_with_inv(tau1, cp.h_sup, cp.pi_over_h_sup),
            )
        };

        let min_pos = (tw_f64 - ((frames_cap as i64) as f64) + 3.0).max(0.0);
        let max_pos = tw_f64 - 3.0;
        let pos0_abs = self.anchors_abs[0] + f64::from(tau0 * r_formant);
        let pos1_abs = self.anchors_abs[1] + f64::from(tau1 * r_formant);
        let dry_pos_abs = nominal_center - f64::from(t_dst) + f64::from(self.epoch_phase_offset);
        EpochGrainFrame {
            tap0: prepare_cubic_tap_bounds(
                frames_cap,
                total_written,
                tw_rem,
                min_pos,
                max_pos,
                pos0_abs,
            ),
            tap1: prepare_cubic_tap_bounds(
                frames_cap,
                total_written,
                tw_rem,
                min_pos,
                max_pos,
                pos1_abs,
            ),
            dry_tap: prepare_cubic_tap_bounds(
                frames_cap,
                total_written,
                tw_rem,
                min_pos,
                max_pos,
                dry_pos_abs,
            ),
            frames_cap,
            w0: w0 * cp.level_scale,
            w1: w1 * cp.level_scale,
            unpitched_passthrough: window_pitch_hz <= 40.0
                && clamped_shift.abs() < 1.0e-4
                && p.formant_shift_zero,
        }
    }
}

/// Pre-resolved ring-buffer cubic interpolation tap `(i0, t)` shared across all channels of a frame.
#[derive(Debug, Clone, Copy)]
pub(super) struct CubicRingTap {
    pub i0: usize,
    pub t: f32,
    pub valid: bool,
}

/// Per-sample dual-grain read descriptors shared across channels of a voice.
#[derive(Debug, Clone, Copy)]
pub(super) struct EpochGrainFrame {
    pub tap0: CubicRingTap,
    pub tap1: CubicRingTap,
    pub dry_tap: CubicRingTap,
    pub frames_cap: usize,
    pub w0: f32,
    pub w1: f32,
    pub unpitched_passthrough: bool,
}

impl EpochGrainFrame {
    /// Fused stereo (`channels == 2`) rendering sharing Catmull-Rom basis weights across L and R.
    #[inline(always)]
    #[must_use]
    pub(super) fn render_stereo_mixed(
        &self,
        delay_buffer: &[f32],
        voiced_mix: f32,
        mix: f32,
    ) -> (f32, f32) {
        let (dry_l, dry_r) = eval_cubic_tap_stereo(delay_buffer, self.frames_cap, self.dry_tap);
        if self.unpitched_passthrough || voiced_mix <= 1.0e-4 {
            return (dry_l, dry_r);
        }
        let (g0_l, g0_r) = if self.w0 > 1.0e-6 {
            let (l, r) = eval_cubic_tap_stereo(delay_buffer, self.frames_cap, self.tap0);
            (l * self.w0, r * self.w0)
        } else {
            (0.0, 0.0)
        };
        let (g1_l, g1_r) = if self.w1 > 1.0e-6 {
            let (l, r) = eval_cubic_tap_stereo(delay_buffer, self.frames_cap, self.tap1);
            (l * self.w1, r * self.w1)
        } else {
            (0.0, 0.0)
        };
        let raw_l = g0_l + g1_l;
        let raw_r = g0_r + g1_r;
        let (wet_l, wet_r) = if voiced_mix >= 1.0 - 1.0e-4 {
            (raw_l, raw_r)
        } else {
            let dry_w = 1.0 - voiced_mix;
            (
                dry_l * dry_w + raw_l * voiced_mix,
                dry_r * dry_w + raw_r * voiced_mix,
            )
        };
        let dry_mix = 1.0 - mix;
        (dry_l * dry_mix + wet_l * mix, dry_r * dry_mix + wet_r * mix)
    }

    /// Renders `(wet, aligned_dry)` for channel `ch`, evaluating `dry_tap` once instead of twice.
    #[inline(always)]
    #[must_use]
    pub(super) fn render_channel_and_dry(
        &self,
        delay_buffer: &[f32],
        channels: usize,
        ch: usize,
    ) -> (f32, f32, bool) {
        let dry = eval_cubic_tap(delay_buffer, channels, self.frames_cap, ch, self.dry_tap);
        if self.unpitched_passthrough {
            return (dry, dry, true);
        }
        let g0 = if self.w0 > 1.0e-6 {
            eval_cubic_tap(delay_buffer, channels, self.frames_cap, ch, self.tap0) * self.w0
        } else {
            0.0
        };
        let g1 = if self.w1 > 1.0e-6 {
            eval_cubic_tap(delay_buffer, channels, self.frames_cap, ch, self.tap1) * self.w1
        } else {
            0.0
        };
        (g0 + g1, dry, false)
    }

    /// Renders one channel from `delay_buffer`, blending latency-aligned dry audio on unvoiced consonants.
    #[inline(always)]
    #[must_use]
    pub(super) fn render_channel(
        &self,
        delay_buffer: &[f32],
        channels: usize,
        ch: usize,
        voiced_mix: f32,
    ) -> f32 {
        if voiced_mix <= 1.0e-4 || self.unpitched_passthrough {
            return eval_cubic_tap(delay_buffer, channels, self.frames_cap, ch, self.dry_tap);
        }
        let g0 = if self.w0 > 1.0e-6 {
            eval_cubic_tap(delay_buffer, channels, self.frames_cap, ch, self.tap0) * self.w0
        } else {
            0.0
        };
        let g1 = if self.w1 > 1.0e-6 {
            eval_cubic_tap(delay_buffer, channels, self.frames_cap, ch, self.tap1) * self.w1
        } else {
            0.0
        };
        let wet = g0 + g1;
        if voiced_mix >= 1.0 - 1.0e-4 {
            return wet;
        }
        let dry = eval_cubic_tap(delay_buffer, channels, self.frames_cap, ch, self.dry_tap);
        dry * (1.0 - voiced_mix) + wet * voiced_mix
    }
}

#[inline(always)]
fn raised_cosine_with_inv(tau: f32, half_width: f32, pi_over_half_width: f32) -> f32 {
    let abs_tau = tau.abs();
    if abs_tau >= half_width || pi_over_half_width <= 0.0 {
        return 0.0;
    }
    f32::midpoint(
        1.0,
        crate::fast_math::trig::fast_cos(abs_tau * pi_over_half_width),
    )
}

/// Snaps `nominal_center` onto the dominant positive glottal peak with parabolic sub-sample refinement.
fn find_glottal_epoch_peak(
    delay_buffer: &[f32],
    channels: usize,
    frames_cap: usize,
    total_written: u64,
    nominal_center: f64,
    prev_epoch_opt: Option<f64>,
    t_src: f32,
) -> f64 {
    let t_src_f64 = f64::from(t_src.max(16.0));
    let (search_center, radius) = if let Some(prev_ep) = prev_epoch_opt {
        let periods = MissingFloatExt::round(((nominal_center - prev_ep) / t_src_f64) as f32);
        let predicted = prev_ep + f64::from(periods) * t_src_f64;
        if (predicted - nominal_center).abs() <= f64::from(MAX_EPOCH_DRIFT_FRAC * t_src) {
            (predicted, (TRACKED_EPOCH_SEARCH_FRAC * t_src) as isize)
        } else {
            (nominal_center, (FRESH_EPOCH_SEARCH_FRAC * t_src) as isize)
        }
    } else {
        (nominal_center, (FRESH_EPOCH_SEARCH_FRAC * t_src) as isize)
    };

    let min_valid = (total_written as i64) - (frames_cap as i64) + 5;
    let max_valid = (total_written as i64) - 5;
    if max_valid <= min_valid {
        return nominal_center;
    }

    let center_i = (search_center as i64).clamp(min_valid, max_valid);
    let r = (radius as i64).max(2);
    let lo = (center_i - r).max(min_valid);
    let hi = (center_i + r).min(max_valid);

    let read_mono = |pos_i: i64| -> f32 {
        if pos_i < 0 {
            return 0.0;
        }
        let idx = ((pos_i as u64) % (frames_cap as u64)) as usize;
        let base = idx * channels;
        if channels > 1 {
            f32::midpoint(delay_buffer[base], delay_buffer[base + 1])
        } else {
            delay_buffer[base]
        }
    };
    // 3-tap `[0.25, 0.5, 0.25]` zero-phase smoothing rejects single-sample HF noise spikes.
    let read_smooth = |pos_i: i64| -> f32 {
        0.5 * read_mono(pos_i) + 0.25 * (read_mono(pos_i - 1) + read_mono(pos_i + 1))
    };

    let inv_r = 1.0 / (r.max(1) as f32);
    let mut best_i = center_i;
    let mut best_score = f32::NEG_INFINITY;
    let mut p = lo;
    while p <= hi {
        let v = read_smooth(p);
        let dist = ((p - center_i).abs() as f32) * inv_r;
        let prox = (1.0 - EPOCH_CENTER_PROXIMITY_BIAS * dist * dist).max(0.5);
        let score = if v >= 0.0 { v * prox } else { v / prox };
        if score > best_score {
            best_score = score;
            best_i = p;
        }
        p += 1;
    }

    let mut frac = 0.0_f64;
    if best_i > lo && best_i < hi {
        let y0 = read_smooth(best_i - 1);
        let y1 = read_smooth(best_i);
        let y2 = read_smooth(best_i + 1);
        let denom = 2.0 * (2.0 * y1 - y0 - y2);
        if denom > 1.0e-6 {
            frac = f64::from(((y0 - y2) / denom).clamp(-0.5, 0.5));
        }
    }
    (best_i as f64) + frac
}

#[inline(always)]
#[must_use]
fn prepare_cubic_tap_bounds(
    frames_cap: usize,
    total_written: u64,
    tw_rem: usize,
    min_pos: f64,
    max_pos: f64,
    pos_abs: f64,
) -> CubicRingTap {
    if pos_abs < 0.0 || max_pos <= 0.0 {
        return CubicRingTap {
            i0: 0,
            t: 0.0,
            valid: false,
        };
    }
    let clamped = pos_abs.clamp(min_pos, max_pos);
    let idx_u64 = clamped as i64 as u64;
    let t = (clamped - (idx_u64 as i64 as f64)) as f32;
    let delta = (total_written.saturating_sub(idx_u64)) as usize;
    let idx_rem = if tw_rem >= delta {
        tw_rem - delta
    } else {
        (tw_rem + frames_cap).saturating_sub(delta)
    };
    let i0 = if idx_rem > 0 {
        idx_rem - 1
    } else {
        frames_cap - 1
    };
    CubicRingTap { i0, t, valid: true }
}

#[inline(always)]
#[must_use]
fn eval_cubic_tap_stereo(delay_buffer: &[f32], frames_cap: usize, tap: CubicRingTap) -> (f32, f32) {
    if !tap.valid {
        return (0.0, 0.0);
    }
    let i0 = tap.i0;
    let t = tap.t;
    let t2 = t * t;
    let t3 = t2 * t;
    let c0 = -0.5 * t3 + t2 - 0.5 * t;
    let c1 = 1.5 * t3 - 2.5 * t2 + 1.0;
    let c2 = -1.5 * t3 + 2.0 * t2 + 0.5 * t;
    let c3 = 0.5 * t3 - 0.5 * t2;
    if i0 + 3 < frames_cap {
        let base = i0 * 2;
        let s = &delay_buffer[base..base + 8];
        let l = c0.fast_mul_add(
            s[0],
            c1.fast_mul_add(s[2], c2.fast_mul_add(s[4], c3 * s[6])),
        );
        let r = c0.fast_mul_add(
            s[1],
            c1.fast_mul_add(s[3], c2.fast_mul_add(s[5], c3 * s[7])),
        );
        (l, r)
    } else {
        let i1 = if i0 + 1 < frames_cap { i0 + 1 } else { 0 };
        let i2 = if i1 + 1 < frames_cap { i1 + 1 } else { 0 };
        let i3 = if i2 + 1 < frames_cap { i2 + 1 } else { 0 };
        let l = c0 * delay_buffer[i0 * 2]
            + c1 * delay_buffer[i1 * 2]
            + c2 * delay_buffer[i2 * 2]
            + c3 * delay_buffer[i3 * 2];
        let r = c0 * delay_buffer[i0 * 2 + 1]
            + c1 * delay_buffer[i1 * 2 + 1]
            + c2 * delay_buffer[i2 * 2 + 1]
            + c3 * delay_buffer[i3 * 2 + 1];
        (l, r)
    }
}

#[inline(always)]
#[must_use]
fn eval_cubic_tap(
    delay_buffer: &[f32],
    channels: usize,
    frames_cap: usize,
    ch: usize,
    tap: CubicRingTap,
) -> f32 {
    if !tap.valid {
        return 0.0;
    }
    let i0 = tap.i0;
    let t = tap.t;
    let (p0, p1, p2, p3) = if i0 + 3 < frames_cap {
        let base = i0 * channels + ch;
        (
            delay_buffer[base],
            delay_buffer[base + channels],
            delay_buffer[base + 2 * channels],
            delay_buffer[base + 3 * channels],
        )
    } else {
        let i1 = if i0 + 1 < frames_cap { i0 + 1 } else { 0 };
        let i2 = if i1 + 1 < frames_cap { i1 + 1 } else { 0 };
        let i3 = if i2 + 1 < frames_cap { i2 + 1 } else { 0 };
        (
            delay_buffer[i0 * channels + ch],
            delay_buffer[i1 * channels + ch],
            delay_buffer[i2 * channels + ch],
            delay_buffer[i3 * channels + ch],
        )
    };
    let a0 = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
    let a1 = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
    let a2 = -0.5 * p0 + 0.5 * p2;
    a0.fast_mul_add(t, a1)
        .fast_mul_add(t, a2)
        .fast_mul_add(t, p1)
}

/// Extracts a mono YIN/voicing analysis window centered on the PDC-delayed read head inside
/// `delay_buffer`, causally clamped to written ring-buffer samples (eliminating `36–86 ms`
/// consonant/pitch lookahead skew while locking cleanly during initial warmup).
pub(super) fn fill_pdc_aligned_analysis_window(
    delay_buffer: &[f32],
    channels: usize,
    total_written: u64,
    pdc_delay_frames: usize,
    out_window: &mut [f32],
) {
    let ch_count = channels.max(1);
    let frames_cap = delay_buffer.len() / ch_count;
    let win_len = out_window.len();
    if frames_cap == 0 || win_len == 0 || total_written == 0 {
        out_window.fill(0.0);
        return;
    }
    let cap_u64 = frames_cap as u64;
    let read_mono = |abs_frame: u64| -> f32 {
        let ring_idx = (abs_frame % cap_u64) as usize;
        let base = ring_idx * ch_count;
        if ch_count > 1 {
            f32::midpoint(delay_buffer[base], delay_buffer[base + 1])
        } else {
            delay_buffer[base]
        }
    };

    let avail = total_written.min(cap_u64) as usize;
    let first_valid_abs = total_written - (avail as u64);
    if avail < win_len {
        let pad = win_len - avail;
        out_window[..pad].fill(0.0);
        for (k, slot) in out_window[pad..].iter_mut().enumerate() {
            *slot = read_mono(first_valid_abs + (k as u64));
        }
        return;
    }

    let read_center = (total_written.saturating_sub(1) as i64) - (pdc_delay_frames as i64);
    let ideal_start = read_center - ((win_len / 2) as i64);
    let min_start = first_valid_abs as i64;
    let max_start = (total_written - (win_len as u64)) as i64;
    let start_abs = ideal_start.clamp(min_start, max_start) as u64;
    for (k, slot) in out_window.iter_mut().enumerate() {
        *slot = read_mono(start_abs + (k as u64));
    }
}

/// Classifies whether the current analysis window is voiced (`1.0`) or unvoiced frication (`0.0`)
/// using sample-rate-invariant zero-crossing frequency (`Hz`) paired with YIN periodicity.
#[must_use]
pub(super) fn classify_voiced_target(
    window: &[f32],
    sample_rate: f32,
    rms: f32,
    silence_thresh: f32,
    has_valid_yin_pitch: bool,
) -> f32 {
    if rms <= silence_thresh || window.len() < 8 {
        return 1.0;
    }
    let mut zero_crossings = 0_usize;
    let mut prev = window[0];
    for &s in &window[1..] {
        if (s >= 0.0) != (prev >= 0.0) {
            zero_crossings += 1;
        }
        prev = s;
    }
    let zcr_hz = (zero_crossings as f32) * 0.5 * sample_rate / ((window.len() - 1) as f32);
    if zcr_hz >= HARD_SIBILANT_ZCR_HZ {
        return 0.0;
    }
    if !has_valid_yin_pitch && zcr_hz >= UNVOICED_FRICATIVE_ZCR_HZ {
        return 0.0;
    }
    1.0
}

/// Exact mean delay (`0.5 * window_samples`) of [`PitchLockNode::step_grain_phase`].
#[inline]
#[must_use]
pub(super) fn varispeed_nominal_delay(window_pitch_hz: f32, sample_rate: f32) -> f32 {
    let eff_sr = sample_rate.max(8_000.0);
    if window_pitch_hz > 40.0 {
        let period_samples = eff_sr / window_pitch_hz.clamp(40.0, 1200.0);
        let max_win = ((MAX_WINDOW_MS / 1000.0) * eff_sr).max(96.0);
        0.5 * (2.0 * period_samples).clamp(96.0, max_win)
    } else {
        0.008 * eff_sr
    }
}

#[inline]
#[must_use]
pub(super) const fn finite_or(val: f32, default: f32) -> f32 {
    if val.is_finite() { val } else { default }
}

impl PitchLockNode {
    #[inline]
    pub(super) fn calculate_shift_with_alpha(&mut self, amount: f32, alpha: f32) -> f32 {
        let shift_semitones = self.cached_ratio_semitones * amount;
        self.shift_smoother.alpha = alpha;
        self.shift_smoother.set_target(shift_semitones);
        self.shift_smoother.process()
    }

    #[inline]
    pub(super) fn smooth_window_pitch_hz(&mut self, win_alpha: f32) {
        let target_win_pitch = if self.detected_pitch_hz > 40.0 {
            self.detected_pitch_hz
        } else if self.state.reference_pitch > 40.0 {
            self.state.reference_pitch
        } else {
            0.0
        };
        if target_win_pitch > 40.0 {
            if self.window_pitch_hz <= 40.0 {
                self.window_pitch_hz = target_win_pitch;
            } else {
                self.window_pitch_hz += win_alpha * (target_win_pitch - self.window_pitch_hz);
            }
        }
    }

    #[inline]
    pub(super) fn update_phase_varispeed(
        &mut self,
        smoothed_shift: f32,
        sample_rate: f32,
        win_alpha: f32,
    ) -> (f32, f32, f32, f32) {
        self.smooth_window_pitch_hz(win_alpha);
        Self::step_grain_phase(
            &mut self.phase,
            smoothed_shift,
            self.window_pitch_hz,
            sample_rate,
        )
    }

    pub(super) fn process_channel_varispeed(
        &mut self,
        in_sample: f32,
        (c, channels): (usize, usize),
        phase_data: (f32, f32, f32, f32),
        smoothed_shift: f32,
        (voiced_mix, nominal_dry_delay, mix): (f32, f32, f32),
    ) -> f32 {
        let (delay_samples_1, delay_samples_2, window_1, window_2) = phase_data;
        let prev_write = if self.write_pos > 0 {
            self.write_pos - 1
        } else {
            (self.delay_buffer.len() / channels).saturating_sub(1)
        };
        let pdc_delay =
            super::pdc_delay_frames_for_shift(self.last_smoother_sr, self.state.pitch_shift) as f32;
        if mix <= 1.0e-5 && self.mix <= 1.0e-5 {
            return in_sample;
        }
        if self.state.reference_pitch < 0.0
            && self.state.mode == super::PITCH_LOCK_MODE_MELODY
            && smoothed_shift.abs() < 1e-4
            && self.state.formant_shift.abs() < 1e-4
        {
            return Self::get_delayed_sample(
                &self.delay_buffer,
                prev_write,
                channels,
                c,
                pdc_delay,
            );
        }

        let varispeed_pad = (pdc_delay - nominal_dry_delay).max(0.0);
        let out_1 = Self::get_delayed_sample(
            &self.delay_buffer,
            prev_write,
            channels,
            c,
            delay_samples_1 + varispeed_pad,
        );
        let out_2 = Self::get_delayed_sample(
            &self.delay_buffer,
            prev_write,
            channels,
            c,
            delay_samples_2 + varispeed_pad,
        );
        let varispeed_wet = Self::apply_formant_tilt(
            out_1 * window_1 + out_2 * window_2,
            &mut self.formant_filter_state[c],
            smoothed_shift,
            self.state.formant_shift,
            false,
            self.last_smoother_sr,
        );
        let dry_delayed =
            Self::get_delayed_sample(&self.delay_buffer, prev_write, channels, c, pdc_delay);
        let shifted_sample = dry_delayed * (1.0 - voiced_mix) + varispeed_wet * voiced_mix;
        dry_delayed * (1.0 - mix) + shifted_sample * mix
    }

    #[inline]
    pub(super) fn step_grain_phase(
        phase: &mut f32,
        smoothed_shift: f32,
        detected_pitch_hz: f32,
        sample_rate: f32,
    ) -> (f32, f32, f32, f32) {
        let ratio = semitone_ratio(smoothed_shift);
        let eff_sr = sample_rate.max(8_000.0);
        let nominal_window_samples = (16.0 / 1000.0) * eff_sr;
        let max_window_samples = ((MAX_WINDOW_MS / 1000.0) * eff_sr).max(96.0);
        let window_samples = if detected_pitch_hz > 40.0 {
            let period_samples = eff_sr / detected_pitch_hz.clamp(40.0, 1200.0);
            (2.0 * period_samples).clamp(96.0, max_window_samples)
        } else {
            nominal_window_samples
        };

        let phase_inc = (1.0 - ratio) / window_samples;
        *phase += phase_inc;
        *phase -= phase.fast_floor();

        let phase_1 = *phase;
        let phase_2 = (*phase + 0.5) % 1.0;

        let delay_samples_1 = phase_1 * window_samples;
        let delay_samples_2 = phase_2 * window_samples;

        let cos_val = crate::fast_math::trig::fast_cos(phase_1 * core::f32::consts::TAU);
        let window_1 = 0.5 * (1.0 - cos_val);
        let window_2 = f32::midpoint(1.0, cos_val);

        (delay_samples_1, delay_samples_2, window_1, window_2)
    }

    #[inline]
    pub(super) fn get_delayed_sample(
        delay_buffer: &[f32],
        write_pos: usize,
        channels: usize,
        c: usize,
        delay_samples: f32,
    ) -> f32 {
        let frames_cap = (delay_buffer.len() / channels).max(1);
        let read_pos = write_pos as f32 - delay_samples;
        let mut read_idx = read_pos.fast_floor() as isize;
        let frac = read_pos - read_idx as f32;
        if read_idx < 0 {
            read_idx += frames_cap as isize;
            if read_idx < 0 {
                read_idx = read_idx.rem_euclid(frames_cap as isize);
            }
        }
        let mut idx0 = read_idx as usize;
        if idx0 >= frames_cap {
            idx0 %= frames_cap;
        }
        let idx1 = if idx0 + 1 < frames_cap { idx0 + 1 } else { 0 };
        let s0 = delay_buffer[idx0 * channels + c];
        let s1 = delay_buffer[idx1 * channels + c];
        s0 + frac * (s1 - s0)
    }

    /// Processes incoming MIDI events (`NoteOn`, `NoteOff`, `PitchBend`, `AllNotesOff`)
    /// with zero heap allocations on the real-time audio thread.
    pub fn handle_midi_event_impl(&mut self, event: TimedMidiEvent) {
        match event.event {
            MidiEvent::NoteOn {
                channel,
                note,
                velocity,
            } => {
                if !velocity.is_finite() || velocity <= 0.0 {
                    self.remove_active_note(channel, note);
                    return;
                }
                self.last_midi_note = Some((note, channel));
                for slot in &mut self.active_notes {
                    if let Some((n, ch, vel)) = slot
                        && *n == note
                        && *ch == channel
                    {
                        *vel = velocity;
                        return;
                    }
                }
                for slot in &mut self.active_notes {
                    if slot.is_none() {
                        *slot = Some((note, channel, velocity));
                        return;
                    }
                }
                self.active_notes.copy_within(1..MAX_ACTIVE_MIDI_NOTES, 0);
                self.active_notes[MAX_ACTIVE_MIDI_NOTES - 1] = Some((note, channel, velocity));
            }
            MidiEvent::NoteOff { channel, note, .. } => {
                self.remove_active_note(channel, note);
            }
            MidiEvent::PitchBend { channel, value } => {
                if value.is_finite() {
                    let ch = (channel as usize) & 0x0F;
                    let bend_range = if ch > 0 { 48.0 } else { 2.0 };
                    self.channel_bend_semitones[ch] = value.clamp(-1.0, 1.0) * bend_range;
                }
            }
            MidiEvent::ControlChange {
                controller: 120 | 123,
                ..
            } => {
                self.active_notes = [None; MAX_ACTIVE_MIDI_NOTES];
                self.channel_bend_semitones = [0.0; 16];
            }
            _ => {}
        }
    }

    pub(super) fn remove_active_note(&mut self, channel: u8, note: u8) {
        let mut write_idx = 0;
        for read_idx in 0..MAX_ACTIVE_MIDI_NOTES {
            if let Some((n, ch, vel)) = self.active_notes[read_idx]
                && !(n == note && ch == channel)
            {
                self.active_notes[write_idx] = Some((n, ch, vel));
                write_idx += 1;
            }
        }
        for slot in &mut self.active_notes[write_idx..] {
            *slot = None;
        }
    }

    pub fn handle_message_impl(&mut self, message: GraphMessage) {
        match message {
            GraphMessage::Custom(state_any) => {
                if let Some(state) = state_any.as_any().downcast_ref::<PitchLockState>() {
                    self.speed = state.speed;
                    self.amount = state.amount;
                    self.mix = state.mix;
                    self.root = f32::from(state.root);
                    self.scale = f32::from(state.scale);
                    self.mode = f32::from(state.mode);
                    self.formant_preserve = if state.formant_preserve { 1.0 } else { 0.0 };
                    self.formant_shift = state.formant_shift;
                    self.pitch_shift = state.pitch_shift;
                    self.spread = state.spread;
                    self.dry = state.dry;
                    self.reference_pitch = state.reference_pitch;
                    self.sync_state_from_fields();
                }
            }
            GraphMessage::SingleMidiEvent(event) => {
                self.handle_midi_event_impl(event);
            }
            GraphMessage::MidiEvent(events) => {
                for event in events {
                    self.handle_midi_event_impl(event);
                }
            }
            _ => {}
        }
    }
}
