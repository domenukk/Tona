//! Block-level stereo fast-path, modulated multi-mode general loop, and smoothed
//! `send_level` output stage for [`super::ReverbNode`].

use super::{
    EARLY_SIDE_GAIN, ER_BYPASS_EPSILON, MAX_DAMPING, MAX_DECAY, MAX_ER_LEVEL, MAX_HIGH_DAMPING_HZ,
    MAX_LOW_RT60_MULT, MAX_MOD_DEPTH_SAMPLES, MAX_MOD_RATE_HZ, MAX_PRE_DELAY_MS, MAX_RT60_SECONDS,
    MAX_SAFE_REVERB_INPUT, MAX_SAFE_REVERB_OUTPUT, MAX_SIZE, MAX_UNIT_PARAM, MAX_WIDTH,
    MIN_DAMPING, MIN_DECAY, MIN_ER_LEVEL, MIN_HIGH_DAMPING_HZ, MIN_LOW_RT60_MULT,
    MIN_MOD_DEPTH_SAMPLES, MIN_MOD_RATE_HZ, MIN_RT60_SECONDS, MIN_SIZE, MIN_UNIT_PARAM, MIN_WIDTH,
    MS_TO_SECONDS, PLATE_BASE_ER_GAIN, PLATE_IMMEDIATE_ONSET_GAIN, PLATE_MOD_DEPTH_MULT,
    PRE_DELAY_MASK, PRE_DELAY_SIZE, ReverbFrameConfig, ReverbMode, ReverbNode, ReverbNodeInputs,
    blend_mid_side, early::EarlyReflectionOffsets, sanitize_reverb_param, sanitize_reverb_sample,
};
use crate::graph::ProcessContext;

/// Budget-check interval (in samples) inside [`ReverbNode::process_general_frames`].
const BUDGET_CHECK_STRIDE: usize = 16;

impl ReverbNode {
    pub(super) fn apply_send_level(
        &mut self,
        out_raw: &mut [f32],
        frames: usize,
        channels: usize,
        send_level_param: &crate::graph::Param<'_>,
    ) {
        let send_const = send_level_param.is_constant();
        if send_const
            && self.send_level_smoother.is_settled()
            && self.send_level_smoother.current == 1.0
        {
            return;
        }
        let channels = channels.max(1);
        for (i, frame) in out_raw.chunks_exact_mut(channels).take(frames).enumerate() {
            if !send_const {
                self.send_level_smoother.set_target(sanitize_reverb_param(
                    send_level_param.at(i),
                    self.send_level,
                    MIN_UNIT_PARAM,
                    MAX_UNIT_PARAM,
                ));
            }
            let level = self.send_level_smoother.process();
            for sample in frame {
                *sample = sanitize_reverb_sample(*sample * level, MAX_SAFE_REVERB_OUTPUT);
            }
        }
    }

    #[inline(always)]
    fn step_smoothers(&mut self) -> (f32, f32) {
        let mix = self.mix_smoother.process();
        self.fdn.set_feedback(self.decay_smoother.process());
        self.fdn.set_damping(self.damping_smoother.process());
        let er = self.er_level_smoother.process();
        (mix, er)
    }

    pub(super) fn process_fdn_stereo_fast_path(
        &mut self,
        in_raw: &[f32],
        out_raw: &mut [f32],
        frames: usize,
        base_cfg: ReverbFrameConfig,
    ) {
        let hp_pole = base_cfg.hp_pole;
        let pd_samples = base_cfg.pre_delay_samples.min(PRE_DELAY_MASK);
        let pd_r_offset = pd_samples
            .saturating_add(base_cfg.stereo_offset)
            .min(PRE_DELAY_MASK);
        let width = sanitize_reverb_param(self.width, 1.0, MIN_WIDTH, MAX_WIDTH);
        let is_plate = base_cfg.mode == ReverbMode::Plate;
        let mut pd_write = self.pre_delay_write;
        let (mut hp_in_l, mut hp_out_l) = (self.wet_hp_prev_in_l, self.wet_hp_prev_out_l);
        let (mut hp_in_r, mut hp_out_r) = (self.wet_hp_prev_in_r, self.wet_hp_prev_out_r);
        let settled = self.mix_smoother.is_settled()
            && self.decay_smoother.is_settled()
            && self.damping_smoother.is_settled()
            && self.er_level_smoother.is_settled();
        if settled {
            self.fdn.set_feedback(self.decay_smoother.current);
            self.fdn.set_damping(self.damping_smoother.current);
        }
        let (settled_mix, settled_er) = (self.mix_smoother.current, self.er_level_smoother.current);

        for (in_pair, out_pair) in in_raw[..frames * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .zip(out_raw[..frames * 2].as_chunks_mut::<2>().0.iter_mut())
        {
            let (mix, er_amt) = if settled {
                (settled_mix, settled_er)
            } else {
                self.step_smoothers()
            };
            let in_l = sanitize_reverb_sample(in_pair[0], MAX_SAFE_REVERB_INPUT);
            let in_r = sanitize_reverb_sample(in_pair[1], MAX_SAFE_REVERB_INPUT);
            if mix == 0.0 {
                *out_pair = [in_l, in_r];
                continue;
            }
            self.pre_delay_l[pd_write] = in_l;
            self.pre_delay_r[pd_write] = in_r;
            let pd_l = self.pre_delay_l[pd_write.wrapping_sub(pd_samples) & PRE_DELAY_MASK];
            let pd_r = self.pre_delay_r[pd_write.wrapping_sub(pd_r_offset) & PRE_DELAY_MASK];
            let wp = pd_write;
            pd_write = (pd_write + 1) & PRE_DELAY_MASK;

            let hp_l = pd_l - hp_in_l + hp_pole * hp_out_l;
            (hp_in_l, hp_out_l) = (pd_l, hp_l);
            let hp_r = pd_r - hp_in_r + hp_pole * hp_out_r;
            (hp_in_r, hp_out_r) = (pd_r, hp_r);

            let (mut rev_l, mut rev_r) = self.fdn.process(hp_l, hp_r);
            let eff_er = if is_plate {
                rev_l += hp_l * PLATE_IMMEDIATE_ONSET_GAIN;
                rev_r += hp_r * PLATE_IMMEDIATE_ONSET_GAIN;
                (PLATE_BASE_ER_GAIN + er_amt * (1.0 - PLATE_BASE_ER_GAIN)).min(MAX_ER_LEVEL)
            } else {
                er_amt
            };
            if eff_er > ER_BYPASS_EPSILON {
                let (er_l, er_r) = base_cfg.er_offsets.sample(
                    &self.pre_delay_l,
                    &self.pre_delay_r,
                    wp,
                    PRE_DELAY_MASK,
                );
                rev_l += er_l * eff_er;
                rev_r += er_r * eff_er;
            }
            let (out_l, out_r) = blend_mid_side(
                in_l,
                in_r,
                rev_l,
                rev_r,
                (hp_l - hp_r) * EARLY_SIDE_GAIN,
                width,
                mix,
            );
            out_pair[0] = sanitize_reverb_sample(out_l, MAX_SAFE_REVERB_OUTPUT);
            out_pair[1] = sanitize_reverb_sample(out_r, MAX_SAFE_REVERB_OUTPUT);
        }
        self.pre_delay_write = pd_write;
        (self.wet_hp_prev_in_l, self.wet_hp_prev_out_l) = (hp_in_l, hp_out_l);
        (self.wet_hp_prev_in_r, self.wet_hp_prev_out_r) = (hp_in_r, hp_out_r);
    }

    #[inline(always)]
    fn step_general_frame_params(
        &mut self,
        params: &ReverbNodeInputs,
        i: usize,
        mode: ReverbMode,
    ) -> (f32, f32, f32, f32, f32, f32) {
        let sp = sanitize_reverb_param;
        if !params.mix.is_constant() {
            self.mix_smoother
                .set_target(sp(params.mix.at(i), self.mix, 0.0, MAX_UNIT_PARAM));
        }
        if !params.decay.is_constant() {
            self.decay_smoother.set_target(sp(
                params.decay.at(i),
                self.decay,
                MIN_DECAY,
                MAX_DECAY,
            ));
        }
        if !params.damping.is_constant() {
            self.damping_smoother.set_target(sp(
                params.damping.at(i),
                self.damping,
                MIN_DAMPING,
                MAX_DAMPING,
            ));
        }
        if !params.er_level.is_constant() {
            self.er_level_smoother.set_target(sp(
                params.er_level.at(i),
                self.er_level,
                MIN_ER_LEVEL,
                MAX_ER_LEVEL,
            ));
        }
        let mix = self.mix_smoother.process();
        let decay = self.decay_smoother.process();
        let damping = self.damping_smoother.process();
        let er_level = self.er_level_smoother.process();
        self.fdn.set_feedback(decay);
        self.fdn.set_damping(damping);
        if !params.mod_rate.is_constant() {
            self.fdn.set_mod_rate(sp(
                params.mod_rate.at(i),
                self.mod_rate,
                MIN_MOD_RATE_HZ,
                MAX_MOD_RATE_HZ,
            ));
        }
        if !params.mod_depth.is_constant() {
            let md = sp(
                params.mod_depth.at(i),
                self.mod_depth,
                MIN_MOD_DEPTH_SAMPLES,
                MAX_MOD_DEPTH_SAMPLES,
            );
            self.fdn.set_mod_depth(if mode == ReverbMode::Plate {
                (md * PLATE_MOD_DEPTH_MULT).min(MAX_MOD_DEPTH_SAMPLES)
            } else {
                md
            });
        }
        if !params.low_rt60_mult.is_constant() {
            self.fdn.set_low_rt60_mult(sp(
                params.low_rt60_mult.at(i),
                self.low_rt60_mult,
                MIN_LOW_RT60_MULT,
                MAX_LOW_RT60_MULT,
            ));
        }
        if !params.high_damping_hz.is_constant() {
            self.fdn.set_high_damping_hz(sp(
                params.high_damping_hz.at(i),
                self.high_damping_hz,
                MIN_HIGH_DAMPING_HZ,
                MAX_HIGH_DAMPING_HZ,
            ));
        }
        let rt60 = if params.rt60.is_constant() {
            self.rt60
        } else {
            let r = sp(
                params.rt60.at(i),
                self.rt60,
                MIN_RT60_SECONDS,
                MAX_RT60_SECONDS,
            );
            if mode != ReverbMode::Gated {
                self.fdn.set_rt60(r);
            }
            r
        };
        let size = if params.size.is_constant() {
            self.size
        } else {
            let s = sp(params.size.at(i), self.size, MIN_SIZE, MAX_SIZE);
            self.fdn.set_size(s);
            s
        };
        (mix, decay, damping, er_level, rt60, size)
    }

    pub(super) fn process_general_frames(
        &mut self,
        in_info: (&[f32], usize, usize),
        out_info: (&mut [f32], usize),
        frames: usize,
        base_cfg: ReverbFrameConfig,
        params: &ReverbNodeInputs,
        context: &ProcessContext<'_>,
    ) {
        let (in_raw, in_channels, available_frames) = in_info;
        let (out_raw, out_channels) = out_info;
        let sp = sanitize_reverb_param;
        let pd_const = params.pre_delay.is_constant();
        let size_const = params.size.is_constant();

        for i in 0..frames {
            if i % BUDGET_CHECK_STRIDE == 0 && context.budget_exceeded() {
                break;
            }
            let (mix, decay, damping, er_level, rt60, size) =
                self.step_general_frame_params(params, i, base_cfg.mode);
            let in_l = if i < available_frames && in_channels > 0 {
                in_raw[i * in_channels]
            } else {
                0.0
            };
            let in_r = if i < available_frames && in_channels > 1 {
                in_raw[i * in_channels + 1]
            } else {
                in_l
            };
            let pre_delay_samples = if pd_const {
                base_cfg.pre_delay_samples
            } else {
                let pd_ms = sp(
                    params.pre_delay.at(i),
                    self.pre_delay,
                    0.0,
                    MAX_PRE_DELAY_MS,
                );
                ((pd_ms * MS_TO_SECONDS * self.sample_rate) as usize).min(PRE_DELAY_MASK)
            };
            let er_offsets = if pd_const && size_const {
                base_cfg.er_offsets
            } else {
                EarlyReflectionOffsets::compute(
                    pre_delay_samples,
                    size,
                    self.sample_rate,
                    PRE_DELAY_SIZE,
                )
            };
            let cfg = ReverbFrameConfig {
                pre_delay_samples,
                mix,
                decay,
                er_level,
                rt60,
                er_offsets,
                damping: Some(damping),
                width: Some(sp(params.width.at(i), self.width, MIN_WIDTH, MAX_WIDTH)),
                tension: Some(sp(params.tension.at(i), self.tension, 0.0, MAX_UNIT_PARAM)),
                shimmer: Some(sp(params.shimmer.at(i), self.shimmer, 0.0, MAX_UNIT_PARAM)),
                ..base_cfg
            };
            let (out_l, out_r) = self.process_frame(in_l, in_r, cfg);
            if out_channels > 0 {
                out_raw[i * out_channels] = out_l;
                if out_channels > 1 {
                    out_raw[i * out_channels + 1] = out_r;
                }
            }
        }
    }
}
