//! Zero-allocation dual-slot equal-power crossfader for [`super::StereoPartitionedReverb`].
//!
//! Uses a zero-transcendental 2D rotor recurrence across `45 ms` equal-power zone transitions,
//! [`ParameterSmoother`] (`15 ms`) for click-free portal-bleed wet updates, unconditional FDL reset
//! on incoming slots and zero-wet bypass entry (eliminating ghost tails), and mid-fade louder-slot
//! preservation so rapid `< 45 ms` re-triggers never drop active tails.

use alloc::sync::Arc;
use core::f32::consts::FRAC_PI_2;

use super::{
    STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ, STEREO_CONV_DEFAULT_WET_MIX, StereoFrame, StereoIrPreset,
    StereoPartitionedReverb, StereoPresetBank, sanitize_clamp, sanitize_finite_zero,
    sanitize_sample_rate,
};
use crate::dsp::{simd as tb_simd, smoother::ParameterSmoother};

/// Default equal-power crossfade duration in milliseconds (`45 ms` = `2,160` frames @ `48 kHz`).
pub const STEREO_CONV_CROSSFADE_MS: f32 = 45.0;

const MIN_CROSSFADE_MS: f32 = 1.0;
const MAX_CROSSFADE_MS: f32 = 500.0;
const WET_SLEW_SECS: f32 = 0.015;

/// Dual-slot equal-power stereo convolution crossfader with zero RT allocations or FFTs.
#[derive(Debug, Clone)]
pub struct StereoConvolutionCrossfader {
    sample_rate_hz: f32,
    crossfade_ms: f32,
    bank: Arc<StereoPresetBank>,
    slot_a: StereoPartitionedReverb,
    slot_b: StereoPartitionedReverb,
    active_preset: Option<StereoIrPreset>,
    outgoing_preset: Option<StereoIrPreset>,
    active_is_b: bool,
    active_slot_clean: bool,
    fade_pos_frames: usize,
    fade_total_frames: usize,
    rotor_cos: f32,
    rotor_sin: f32,
    step_cos: f32,
    step_sin: f32,
    wet_smoother: ParameterSmoother,
    outgoing_wet_gain: f32,
}

impl Default for StereoConvolutionCrossfader {
    fn default() -> Self {
        Self::new(STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ, STEREO_CONV_CROSSFADE_MS)
    }
}

impl StereoConvolutionCrossfader {
    /// Allocates both stereo convolution slots off-RT starting in zero-CPU bypass (`None`).
    #[must_use]
    pub fn new(sample_rate_hz: f32, crossfade_ms: f32) -> Self {
        let sr = sanitize_sample_rate(sample_rate_hz);
        let fade_ms = sanitize_clamp(
            crossfade_ms,
            STEREO_CONV_CROSSFADE_MS,
            MIN_CROSSFADE_MS,
            MAX_CROSSFADE_MS,
        );
        let bank = StereoPresetBank::for_sample_rate(sr);
        let mut slot_a =
            StereoPartitionedReverb::new_with_precomputed(bank.get(StereoIrPreset::Tunnel));
        let mut slot_b =
            StereoPartitionedReverb::new_with_precomputed(bank.get(StereoIrPreset::Cabin));
        slot_a.set_wet_mix(1.0);
        slot_b.set_wet_mix(1.0);
        let wet_smoother = ParameterSmoother::new_with_time_constant_f32(
            STEREO_CONV_DEFAULT_WET_MIX,
            WET_SLEW_SECS,
            sr,
        );
        Self {
            sample_rate_hz: sr,
            crossfade_ms: fade_ms,
            bank,
            slot_a,
            slot_b,
            active_preset: None,
            outgoing_preset: None,
            active_is_b: false,
            active_slot_clean: true,
            fade_pos_frames: 0,
            fade_total_frames: 0,
            rotor_cos: 1.0,
            rotor_sin: 0.0,
            step_cos: 1.0,
            step_sin: 0.0,
            wet_smoother,
            outgoing_wet_gain: 0.0,
        }
    }

    /// Returns the currently targeted [`StereoIrPreset`] (`None` when bypassed outdoors).
    #[inline]
    #[must_use]
    pub const fn active_preset(&self) -> Option<StereoIrPreset> {
        self.active_preset
    }

    /// Returns `true` while an equal-power preset crossfade is active.
    #[inline]
    #[must_use]
    pub const fn is_crossfading(&self) -> bool {
        self.fade_pos_frames < self.fade_total_frames
    }

    /// Returns `true` when settled in zero-CPU bypass (`None` or settled `wet_mix == 0.0`).
    #[inline]
    #[must_use]
    pub fn is_settled_bypass(&self) -> bool {
        !self.is_crossfading()
            && (self.active_preset.is_none()
                || (self.wet_smoother.is_settled() && self.wet_smoother.current <= 0.0))
    }

    /// Smoothly updates the active slot wet gain (snapping immediately only while bypassed).
    pub const fn set_wet_mix(&mut self, wet_mix: f32) {
        let clamped = sanitize_clamp(wet_mix, 0.0, 0.0, 1.0);
        if !self.is_crossfading() && self.active_preset.is_none() {
            self.wet_smoother.set_immediate(clamped);
        } else {
            self.wet_smoother.set_target(clamped);
        }
    }

    /// Returns the target wet-mix gain in `[0.0, 1.0]`.
    #[inline]
    #[must_use]
    pub const fn wet_mix(&self) -> f32 {
        self.wet_smoother.target
    }

    /// Snaps immediately to `target` and `wet_mix` while silent/asleep, resetting FDL state.
    pub fn snap_to_preset_with_wet_mix(&mut self, target: Option<StereoIrPreset>, wet_mix: f32) {
        let clamped = sanitize_clamp(wet_mix, 0.0, 0.0, 1.0);
        self.outgoing_preset = None;
        self.active_preset = target;
        self.fade_pos_frames = 0;
        self.fade_total_frames = 0;
        self.rotor_cos = 1.0;
        self.rotor_sin = 0.0;
        self.wet_smoother.set_immediate(clamped);
        self.outgoing_wet_gain = 0.0;
        if let Some(preset) = target {
            let active = if self.active_is_b {
                &mut self.slot_b
            } else {
                &mut self.slot_a
            };
            // `self.bank` owns a strong `Arc` to every preset, so `prev` never deallocates here.
            let prev = active.set_precomputed_ir_and_reset(self.bank.get(preset));
            drop(prev);
            active.set_wet_mix(1.0);
        }
        self.active_slot_clean = true;
    }

    /// Transitions smoothly to `target` keeping the current target wet gain (`0` RT allocs/FFTs).
    pub fn set_target_preset(&mut self, target: Option<StereoIrPreset>) {
        self.set_target_preset_with_wet_mix(target, self.wet_smoother.target);
    }

    /// Transitions smoothly to `target` at `target_wet_mix` over `crossfade_ms`, preserving the
    /// louder active/outgoing slot on rapid `< 45 ms` re-triggers and resetting dormant FDL state.
    ///
    /// When `target` is `None`, `wet_smoother` is immediately updated to `target_wet_mix` while
    /// `outgoing_wet_gain` carries the outgoing reverb tail through the full equal-power fade-out.
    pub fn set_target_preset_with_wet_mix(
        &mut self,
        target: Option<StereoIrPreset>,
        target_wet_mix: f32,
    ) {
        let clamped_wet = sanitize_clamp(target_wet_mix, 0.0, 0.0, 1.0);
        if self.active_preset == target {
            if target.is_some() {
                self.set_wet_mix(clamped_wet);
            } else {
                self.wet_smoother.set_immediate(clamped_wet);
            }
            return;
        }
        if self.is_crossfading() {
            let out_level = if self.outgoing_preset.is_some() {
                (self.outgoing_wet_gain * self.rotor_cos).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let in_level = if self.active_preset.is_some() {
                (self.wet_smoother.current * self.rotor_sin).clamp(0.0, 1.0)
            } else {
                0.0
            };
            if out_level > in_level {
                self.outgoing_wet_gain = out_level;
            } else {
                self.outgoing_wet_gain = in_level;
                self.outgoing_preset = self.active_preset;
                self.active_is_b = !self.active_is_b;
            }
        } else {
            self.outgoing_wet_gain = self.wet_smoother.current.clamp(0.0, 1.0);
            self.outgoing_preset = self.active_preset;
            self.active_is_b = !self.active_is_b;
        }
        self.active_preset = target;
        if let Some(preset) = target {
            let precomputed = self.bank.get(preset);
            let incoming = if self.active_is_b {
                &mut self.slot_b
            } else {
                &mut self.slot_a
            };
            let prev = incoming.set_precomputed_ir_and_reset(precomputed);
            drop(prev);
            incoming.set_wet_mix(1.0);
            self.active_slot_clean = true;
            self.wet_smoother.set_immediate(clamped_wet);
        } else {
            self.wet_smoother.set_immediate(clamped_wet);
            self.active_slot_clean = true;
        }
        let frames = f64::from(self.crossfade_ms) * 0.001 * f64::from(self.sample_rate_hz);
        let total = (libm::round(frames) as usize).max(1);
        let d_theta = FRAC_PI_2 / (total as f32);
        self.fade_total_frames = total;
        self.fade_pos_frames = 0;
        self.rotor_cos = 1.0;
        self.rotor_sin = 0.0;
        self.step_cos = libm::cosf(d_theta);
        self.step_sin = libm::sinf(d_theta);
    }

    /// Clears both convolution slots and resets fade state immediately (`0` allocations).
    pub fn reset(&mut self) {
        self.slot_a.reset();
        self.slot_b.reset();
        self.active_preset = None;
        self.outgoing_preset = None;
        self.active_slot_clean = true;
        self.fade_pos_frames = 0;
        self.fade_total_frames = 0;
        self.rotor_cos = 1.0;
        self.rotor_sin = 0.0;
        self.outgoing_wet_gain = 0.0;
    }

    #[inline]
    fn ensure_active_slot_clean_for_bypass(&mut self) {
        if !self.active_slot_clean {
            if self.active_is_b {
                self.slot_b.reset();
            } else {
                self.slot_a.reset();
            }
            self.active_slot_clean = true;
        }
    }

    /// Processes one stereo frame with zero heap allocations and zero-trig rotor crossfading.
    #[inline]
    #[must_use]
    pub fn process_sample(&mut self, left: f32, right: f32) -> StereoFrame {
        let in_l = sanitize_finite_zero(left);
        let in_r = sanitize_finite_zero(right);
        let fading = self.fade_pos_frames < self.fade_total_frames;

        if !fading
            && (self.active_preset.is_none()
                || (self.wet_smoother.is_settled() && self.wet_smoother.current <= 0.0))
        {
            self.ensure_active_slot_clean_for_bypass();
            return StereoFrame::default();
        }

        let wet_in = if self.wet_smoother.is_settled() {
            self.wet_smoother.current
        } else {
            self.wet_smoother.process()
        };

        let (gain_in, gain_out) = if fading {
            let next_cos = self.rotor_cos * self.step_cos - self.rotor_sin * self.step_sin;
            let next_sin = self.rotor_sin * self.step_cos + self.rotor_cos * self.step_sin;
            self.rotor_cos = next_cos.clamp(0.0, 1.0);
            self.rotor_sin = next_sin.clamp(0.0, 1.0);
            self.fade_pos_frames += 1;
            if self.fade_pos_frames >= self.fade_total_frames {
                self.outgoing_preset = None;
                self.outgoing_wet_gain = 0.0;
                (1.0, 0.0)
            } else {
                (self.rotor_sin, self.rotor_cos)
            }
        } else {
            (1.0, 0.0)
        };

        let in_sample = if self.active_preset.is_some() {
            self.active_slot_clean = false;
            if self.active_is_b {
                self.slot_b.process_sample(in_l, in_r)
            } else {
                self.slot_a.process_sample(in_l, in_r)
            }
        } else {
            StereoFrame::default()
        };

        let out_sample = if fading && self.outgoing_preset.is_some() {
            if self.active_is_b {
                self.slot_a.process_sample(in_l, in_r)
            } else {
                self.slot_b.process_sample(in_l, in_r)
            }
        } else {
            StereoFrame::default()
        };

        let scale_in = gain_in * wet_in;
        let scale_out = gain_out * self.outgoing_wet_gain;
        StereoFrame {
            left: in_sample.left * scale_in + out_sample.left * scale_out,
            right: in_sample.right * scale_in + out_sample.right * scale_out,
        }
    }

    /// Processes a stereo block in place (`0` allocs), taking the SIMD block fast path when settled.
    pub fn process_block_stereo(
        &mut self,
        dry_l: &[f32],
        dry_r: &[f32],
        wet_l: &mut [f32],
        wet_r: &mut [f32],
    ) {
        let len = dry_l
            .len()
            .min(dry_r.len())
            .min(wet_l.len())
            .min(wet_r.len());
        let (Some(dl), Some(dr), Some(wl), Some(wr)) = (
            dry_l.get(..len),
            dry_r.get(..len),
            wet_l.get_mut(..len),
            wet_r.get_mut(..len),
        ) else {
            return;
        };

        if !self.is_crossfading() && self.wet_smoother.is_settled() {
            let wet_gain = self.wet_smoother.current;
            if self.active_preset.is_none() || wet_gain <= 0.0 {
                self.ensure_active_slot_clean_for_bypass();
                wl.fill(0.0);
                wr.fill(0.0);
                return;
            }
            self.active_slot_clean = false;
            let active = if self.active_is_b {
                &mut self.slot_b
            } else {
                &mut self.slot_a
            };
            active.process_block_stereo(dl, dr, wl, wr);
            if (wet_gain - 1.0).abs() > 1.0e-6 {
                tb_simd::scale(wl, wet_gain);
                tb_simd::scale(wr, wet_gain);
            }
            return;
        }

        for (((&il, &ir), ol), or) in dl.iter().zip(dr).zip(wl.iter_mut()).zip(wr.iter_mut()) {
            let s = self.process_sample(il, ir);
            *ol = s.left;
            *or = s.right;
        }
    }
}
