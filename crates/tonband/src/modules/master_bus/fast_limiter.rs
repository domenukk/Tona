//! Register-resident stereo limiter and telemetry fast-paths for `MasterBusNode`.

use alloc::{vec, vec::Vec};

use super::{MasterBusNode, fast_dsp::MasterBusFastState};
use crate::{
    dsp::{ParameterSmoother, zdf_ladder::flush_denormal},
    fast_math::{FastMathExt, db_to_linear, fast_exp},
    graph::{DataBatch, DataValue},
    modules::{
        limiter::LimiterNode,
        metering::{CorrelationMeterNode, LufsMeterNode, lufs_control_value},
    },
    resample::Downsampler,
};

const LIMITER_RING_LEN: usize = 16_384;
const LIMITER_RING_MASK: usize = LIMITER_RING_LEN - 1;
const MAX_LOOKAHEAD_MS: f32 = 50.0;
const MS_TO_SECONDS: f32 = 0.001;
const MIN_RELEASE_MS: f32 = 0.1;
const MIN_LIMIT_LINEAR: f32 = 1e-6;
const MAX_LIMIT_LINEAR: f32 = 1.0;
const UNITY_GAIN: f32 = 1.0;
const MAKEUP_SMOOTH_ALPHA: f32 = 0.01;
const SWITCH_THRESHOLD: f32 = 0.5;
const OVERSAMPLE_FACTOR_2X: usize = 2;
const UNITY_SETTLED_FLOOR: f32 = 0.999_999_9;

#[derive(Debug)]
pub(super) struct FastStereoLimiter {
    delay_lr: Vec<[f32; 2]>,
    makeup_delay: Vec<f32>,
    cursor: usize,
    min_ring: Vec<(u32, f32)>,
    q_head: usize,
    q_tail: usize,
    hold_samples: u32,
    ramp_ring: Vec<f32>,
    ramp_len: usize,
    ramp_cursor: usize,
    ramp_sum: f64,
    inv_ramp_len: f64,
    non_unity_in_ramp: usize,
    release_coeff: f32,
    released_gain: f32,
    sample_index: u32,
    makeup_smoother: ParameterSmoother,
    fresh: bool,
}

impl FastStereoLimiter {
    pub(super) fn new() -> Self {
        Self {
            delay_lr: vec![[0.0; 2]; LIMITER_RING_LEN],
            makeup_delay: vec![UNITY_GAIN; LIMITER_RING_LEN],
            cursor: 0,
            min_ring: vec![(0, UNITY_GAIN); LIMITER_RING_LEN],
            q_head: 0,
            q_tail: 0,
            hold_samples: 1,
            ramp_ring: vec![UNITY_GAIN; LIMITER_RING_LEN],
            ramp_len: 1,
            ramp_cursor: 0,
            ramp_sum: 1.0,
            inv_ramp_len: 1.0,
            non_unity_in_ramp: 0,
            release_coeff: 0.0,
            released_gain: UNITY_GAIN,
            sample_index: 0,
            makeup_smoother: ParameterSmoother::new(UNITY_GAIN, MAKEUP_SMOOTH_ALPHA),
            fresh: true,
        }
    }

    pub(super) fn reset(&mut self) {
        self.delay_lr.fill([0.0; 2]);
        self.makeup_delay.fill(UNITY_GAIN);
        self.cursor = 0;
        self.q_head = 0;
        self.q_tail = 0;
        self.ramp_ring[..self.ramp_len].fill(UNITY_GAIN);
        self.ramp_cursor = 0;
        self.ramp_sum = self.ramp_len as f64;
        self.non_unity_in_ramp = 0;
        self.released_gain = UNITY_GAIN;
        self.sample_index = 0;
        self.fresh = true;
    }

    fn reconfigure(&mut self, ramp_and_hold: usize, release_coeff: f32, makeup_lin: f32) {
        self.release_coeff = release_coeff.clamp(0.0, 1.0);
        if self.fresh {
            self.makeup_smoother.set_immediate(makeup_lin);
            self.fresh = false;
        } else {
            self.makeup_smoother.set_target(makeup_lin);
        }
        let n = ramp_and_hold.clamp(1, LIMITER_RING_LEN - 1);
        if n == self.ramp_len && n as u32 == self.hold_samples {
            return;
        }
        self.hold_samples = n as u32;
        self.ramp_len = n;
        self.inv_ramp_len = 1.0 / n as f64;
        self.q_head = 0;
        self.q_tail = 0;
        let fill_g = self.released_gain.clamp(0.0, UNITY_GAIN);
        self.ramp_ring[..n].fill(fill_g);
        self.ramp_cursor = 0;
        self.ramp_sum = f64::from(fill_g) * n as f64;
        self.non_unity_in_ramp = if fill_g < UNITY_GAIN { n } else { 0 };
    }

    #[inline(always)]
    fn step_gain(&mut self, required_gain: f32) -> f32 {
        let idx = self.sample_index;
        self.sample_index = idx.wrapping_add(1);

        if required_gain >= UNITY_GAIN
            && self.q_head == self.q_tail
            && self.non_unity_in_ramp == 0
            && self.released_gain >= UNITY_SETTLED_FLOOR
        {
            self.released_gain = UNITY_GAIN;
            return UNITY_GAIN;
        }

        while self.q_head != self.q_tail {
            let (front_idx, _) = self.min_ring[self.q_head & LIMITER_RING_MASK];
            if idx.wrapping_sub(front_idx) >= self.hold_samples {
                self.q_head = self.q_head.wrapping_add(1);
            } else {
                break;
            }
        }

        if required_gain < UNITY_GAIN {
            while self.q_head != self.q_tail {
                let back_slot = self.q_tail.wrapping_sub(1) & LIMITER_RING_MASK;
                if self.min_ring[back_slot].1 >= required_gain {
                    self.q_tail = self.q_tail.wrapping_sub(1);
                } else {
                    break;
                }
            }
            self.min_ring[self.q_tail & LIMITER_RING_MASK] = (idx, required_gain);
            self.q_tail = self.q_tail.wrapping_add(1);
        }

        let held = if self.q_head == self.q_tail {
            UNITY_GAIN
        } else {
            self.min_ring[self.q_head & LIMITER_RING_MASK].1
        };

        let averaged = if held >= UNITY_GAIN && self.non_unity_in_ramp == 0 {
            UNITY_GAIN
        } else {
            let old = self.ramp_ring[self.ramp_cursor];
            if old < UNITY_GAIN {
                self.non_unity_in_ramp -= 1;
            }
            self.ramp_ring[self.ramp_cursor] = held;
            if held < UNITY_GAIN {
                self.non_unity_in_ramp += 1;
            }
            self.ramp_sum += f64::from(held) - f64::from(old);
            self.ramp_cursor += 1;
            if self.ramp_cursor >= self.ramp_len {
                self.ramp_cursor = 0;
                if self.non_unity_in_ramp == 0 {
                    self.ramp_sum = self.ramp_len as f64;
                } else {
                    self.ramp_sum = self.ramp_ring[..self.ramp_len]
                        .iter()
                        .copied()
                        .map(f64::from)
                        .sum();
                }
            } else if self.non_unity_in_ramp == 0 {
                self.ramp_sum = self.ramp_len as f64;
            }
            ((self.ramp_sum * self.inv_ramp_len) as f32).min(UNITY_GAIN)
        };

        self.released_gain = if averaged < self.released_gain {
            averaged
        } else {
            flush_denormal(averaged + (self.released_gain - averaged) * self.release_coeff)
        };
        self.released_gain
    }

    #[inline(always)]
    fn step_stereo_frame_unity_makeup(
        &mut self,
        left: f32,
        right: f32,
        lookahead_frames: usize,
        limit_lin: f32,
        min_gain: &mut f32,
    ) -> (f32, f32) {
        let l = if left.is_finite() { left } else { 0.0 };
        let r = if right.is_finite() { right } else { 0.0 };
        let peak = l.abs().max(r.abs());
        let req = if peak > limit_lin {
            limit_lin / peak
        } else {
            UNITY_GAIN
        };
        let gain = self.step_gain(req);
        if gain < *min_gain {
            *min_gain = gain;
        }
        let write = self.cursor;
        let read = write.wrapping_sub(lookahead_frames) & LIMITER_RING_MASK;
        self.delay_lr[write] = [l, r];
        let [dl, dr] = self.delay_lr[read];
        self.cursor = (write + 1) & LIMITER_RING_MASK;
        (
            (dl * gain).clamp(-limit_lin, limit_lin),
            (dr * gain).clamp(-limit_lin, limit_lin),
        )
    }

    #[inline(always)]
    fn step_stereo_frame_with_makeup(
        &mut self,
        left: f32,
        right: f32,
        lookahead_frames: usize,
        limit_lin: f32,
        min_gain: &mut f32,
    ) -> (f32, f32) {
        let makeup = self.makeup_smoother.process();
        let l = if left.is_finite() { left } else { 0.0 };
        let r = if right.is_finite() { right } else { 0.0 };
        let driven_peak = l.abs().max(r.abs()) * makeup;
        let req = if driven_peak > limit_lin {
            limit_lin / driven_peak
        } else {
            UNITY_GAIN
        };
        let gain = self.step_gain(req);
        if gain < *min_gain {
            *min_gain = gain;
        }
        let write = self.cursor;
        let read = write.wrapping_sub(lookahead_frames) & LIMITER_RING_MASK;
        self.delay_lr[write] = [l, r];
        self.makeup_delay[write] = makeup;
        let [dl, dr] = self.delay_lr[read];
        let wet_gain = self.makeup_delay[read] * gain;
        self.cursor = (write + 1) & LIMITER_RING_MASK;
        (
            (dl * wet_gain).clamp(-limit_lin, limit_lin),
            (dr * wet_gain).clamp(-limit_lin, limit_lin),
        )
    }
}

impl MasterBusNode {
    pub(super) fn try_process_limiter_in_place(
        lim: &mut LimiterNode,
        fast: &mut MasterBusFastState,
        batch: &mut DataBatch,
        frames: usize,
        sample_rate: f32,
    ) -> bool {
        if lim.bypass > SWITCH_THRESHOLD || frames == 0 {
            return false;
        }
        let Some(DataValue::Audio(buf)) = batch.get_mut(0) else {
            return false;
        };
        if buf.channels != 2 {
            return false;
        }
        buf.bake_gain();
        let raw = buf.as_raw_mut();
        if raw.len() < frames * 2 {
            return false;
        }
        let sr = sample_rate.max(1.0);
        lim.sample_rate = sr;
        let factor = if lim.oversample > SWITCH_THRESHOLD {
            OVERSAMPLE_FACTOR_2X
        } else {
            1
        };
        let proc_rate = sr * factor as f32;
        let max_la = LIMITER_RING_LEN - 1;
        let base_la = ((lim.lookahead_ms.clamp(0.0, MAX_LOOKAHEAD_MS) * MS_TO_SECONDS * sr)
            .fast_round()
            .max(0.0) as usize)
            .min(max_la / factor);
        let lookahead_frames = base_la * factor;
        let limit_lin = {
            let l = db_to_linear(lim.ceiling);
            if l.is_nan() {
                MAX_LIMIT_LINEAR
            } else {
                l.clamp(MIN_LIMIT_LINEAR, MAX_LIMIT_LINEAR)
            }
        };
        let makeup_lin = {
            let m = db_to_linear(lim.makeup);
            if m.is_finite() && m > 0.0 {
                m
            } else {
                UNITY_GAIN
            }
        };
        let release_coeff =
            fast_exp(-1.0 / (proc_rate * lim.release.max(MIN_RELEASE_MS) * MS_TO_SECONDS));
        let fast_lim = &mut fast.limiter;
        fast_lim.reconfigure(lookahead_frames + 1, release_coeff, makeup_lin);
        let unity_makeup = fast_lim.makeup_smoother.is_settled()
            && (fast_lim.makeup_smoother.current - UNITY_GAIN).abs() <= 1e-6
            && (makeup_lin - UNITY_GAIN).abs() <= 1e-6;

        let mut min_gain = UNITY_GAIN;
        if factor == 1 {
            if unity_makeup {
                for pair in raw[..frames * 2].as_chunks_mut::<2>().0 {
                    *pair = fast_lim
                        .step_stereo_frame_unity_makeup(
                            pair[0],
                            pair[1],
                            lookahead_frames,
                            limit_lin,
                            &mut min_gain,
                        )
                        .into();
                }
            } else {
                for pair in raw[..frames * 2].as_chunks_mut::<2>().0 {
                    *pair = fast_lim
                        .step_stereo_frame_with_makeup(
                            pair[0],
                            pair[1],
                            lookahead_frames,
                            limit_lin,
                            &mut min_gain,
                        )
                        .into();
                }
            }
            lim.current_gr = min_gain;
            return true;
        }

        let ([up_l, up_r, ..], [down_l, down_r, ..]) = (
            lim.input_upsamplers.as_mut_slice(),
            lim.output_downsamplers.as_mut_slice(),
        ) else {
            return false;
        };
        let handled = if unity_makeup {
            Downsampler::try_process_stereo_interleaved_fused_in_place(
                (up_l, up_r),
                (down_l, down_r),
                raw,
                frames,
                |left, right| {
                    fast_lim.step_stereo_frame_unity_makeup(
                        left,
                        right,
                        lookahead_frames,
                        limit_lin,
                        &mut min_gain,
                    )
                },
            )
        } else {
            Downsampler::try_process_stereo_interleaved_fused_in_place(
                (up_l, up_r),
                (down_l, down_r),
                raw,
                frames,
                |left, right| {
                    fast_lim.step_stereo_frame_with_makeup(
                        left,
                        right,
                        lookahead_frames,
                        limit_lin,
                        &mut min_gain,
                    )
                },
            )
        };
        if !handled {
            return false;
        }
        for s in &mut raw[..frames * 2] {
            *s = if s.is_finite() {
                s.clamp(-limit_lin, limit_lin)
            } else {
                0.0
            };
        }
        lim.current_gr = min_gain;
        true
    }

    pub(super) fn try_update_lufs_in_place(
        lufs_node: &mut LufsMeterNode,
        fast: &mut MasterBusFastState,
        batch: &DataBatch,
        frames: usize,
        sample_rate: f32,
    ) -> bool {
        let Some(DataValue::Audio(buf)) = batch.get(0) else {
            return false;
        };
        if buf.channels != 2 {
            return false;
        }
        if lufs_node.is_bypassed || frames == 0 {
            return true;
        }
        let raw = buf.as_raw();
        if raw.len() < frames * 2 {
            return false;
        }
        let gain = buf.gain();
        fast.lufs_meter.set_sample_rate(sample_rate.max(1.0));
        for pair in raw[..frames * 2].as_chunks::<2>().0 {
            if fast.lufs_meter.push_scaled_frame(pair, gain) {
                lufs_node.momentary_lufs = lufs_control_value(fast.lufs_meter.momentary_lufs());
                lufs_node.short_term_lufs = lufs_control_value(fast.lufs_meter.short_term_lufs());
                lufs_node.integrated_lufs = lufs_control_value(fast.lufs_meter.integrated_lufs());
            }
        }
        true
    }

    pub(super) fn try_update_correlation_in_place(
        corr_node: &mut CorrelationMeterNode,
        batch: &DataBatch,
        frames: usize,
    ) -> bool {
        let Some(DataValue::Audio(buf)) = batch.get(0) else {
            return false;
        };
        if buf.channels != 2 {
            return false;
        }
        if corr_node.is_bypassed || frames == 0 {
            return true;
        }
        let raw = buf.as_raw();
        if raw.len() < frames * 2 {
            return false;
        }
        let mut sum_lr = 0.0_f32;
        let mut sum_ll = 0.0_f32;
        let mut sum_rr = 0.0_f32;
        for &[l, r] in raw[..frames * 2].as_chunks::<2>().0 {
            sum_lr += l * r;
            sum_ll += l * l;
            sum_rr += r * r;
        }
        let denom = (sum_ll * sum_rr).fast_sqrt();
        let instant_corr = if denom > 1e-6 { sum_lr / denom } else { 1.0 };
        corr_node.correlation = corr_node.correlation * 0.9 + instant_corr * 0.1;
        true
    }
}
