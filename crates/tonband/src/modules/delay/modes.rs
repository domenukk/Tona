//! Ping-pong, granular, and dispersive spring echo rendering modes for [`super::DelayNode`].

use super::{
    DEFAULT_STEREO_CHANNELS, DelayNode, HERMITE_READ_TAIL_MARGIN, MAX_SPRING_FEEDBACK,
    eval_hermite4,
};
use crate::{
    dsp::ParameterSmoother,
    fast_math::ext::FastMathExt,
    graph::Param,
    modules::grain_delay::{GrainGeometry, advance_grain_phase},
};

const MIN_PP_DELAY_SAMPLES: f32 = 1.0;
const MIN_GRAIN_SIZE_SECONDS: f32 = 0.01;
const MAX_GRAIN_SIZE_SECONDS: f32 = 0.1;
const MAX_GRAIN_PITCH_SEMITONES: f32 = 12.0;
const MAX_GRANULAR_FEEDBACK: f32 = 0.95;
const SPRING_DISPERSION_SCALE: f32 = 0.65;
const MIN_SPRING_DISPERSION: f32 = 0.10;
const MAX_SPRING_DISPERSION: f32 = 0.85;
const SPRING_SATURATION_DRIVE: f32 = 1.25;
const SPRING_DIRECT_FB_WEIGHT: f32 = 0.75;
const SPRING_CROSS_FB_WEIGHT: f32 = 0.25;

/// Per-sample modulation sources of the ping-pong, granular and spring modes.
#[derive(Clone, Copy)]
pub(super) struct ModeParams<'a> {
    pub(super) time: Param<'a>,
    pub(super) feedback: Param<'a>,
    pub(super) mix: Param<'a>,
    pub(super) spread: Param<'a>,
    pub(super) pitch: Param<'a>,
    pub(super) size: Param<'a>,
}

#[inline]
#[must_use]
fn hermite_read_circular(buffer: &[f32], pos: f32, buf_len: usize) -> f32 {
    let pos_floor = pos.fast_floor();
    let frac = pos - pos_floor;
    let idx = pos_floor as usize;
    eval_hermite4(
        buffer[(idx + buf_len - 1) % buf_len],
        buffer[idx % buf_len],
        buffer[(idx + 1) % buf_len],
        buffer[(idx + 2) % buf_len],
        frac,
    )
}

/// Steps `smoother` one sample, retargeting it to `param` at `frame` when the port is
/// driven at audio rate (constant ports keep the block target set in `process`).
#[inline]
fn follow(smoother: &mut ParameterSmoother, param: &Param<'_>, frame: usize) -> f32 {
    if !param.is_constant() {
        smoother.set_target(param.at(frame));
    }
    smoother.process()
}

/// Stereo cross-feed gains `(direct, cross)` of the ping-pong/spring wet signal for `spread`.
#[inline]
fn spread_gains(spread: f32) -> (f32, f32) {
    let angle = (1.0 - spread) * core::f32::consts::FRAC_PI_4;
    (
        crate::fast_math::fast_cos(angle),
        crate::fast_math::fast_sin(angle),
    )
}

impl DelayNode {
    pub(super) fn process_ping_pong_mode(
        &mut self,
        out_raw: &mut [f32],
        frames: usize,
        channels: usize,
        params: &ModeParams<'_>,
    ) {
        let fb_coeffs = self.feedback_filter_coeffs();
        let stereo = channels >= DEFAULT_STEREO_CHANNELS;
        let spread_varies = stereo && !params.spread.is_constant();
        let (mut cos_s, mut sin_s) = if stereo {
            spread_gains(self.spread)
        } else {
            (0.0, 0.0)
        };
        let (buf_l, buf_r): (&mut [f32], &mut [f32]) =
            if !self.buffer_l.is_empty() && !self.buffer_r.is_empty() {
                (&mut self.buffer_l, &mut self.buffer_r)
            } else {
                let half = self.buffer.len() / DEFAULT_STEREO_CHANNELS;
                self.buffer[..half * DEFAULT_STEREO_CHANNELS].split_at_mut(half)
            };
        let buf_len = buf_l.len().min(buf_r.len());
        if buf_len == 0 {
            return;
        }
        let max_delay = (buf_len.saturating_sub(HERMITE_READ_TAIL_MARGIN)) as f32;

        for i in 0..frames {
            let current_time = follow(&mut self.time_smoother, &params.time, i);
            let current_fb = follow(&mut self.feedback_smoother, &params.feedback, i);
            let current_mix = follow(&mut self.mix_smoother, &params.mix, i);
            if spread_varies {
                (cos_s, sin_s) = spread_gains(params.spread.at(i).clamp(0.0, 1.0));
            }
            let mono_in = if channels >= DEFAULT_STEREO_CHANNELS {
                let l_idx = i * channels;
                f32::midpoint(out_raw[l_idx], out_raw[l_idx + 1])
            } else {
                out_raw[i * channels]
            };

            let delay_samples_f =
                (current_time * self.sample_rate).clamp(MIN_PP_DELAY_SAMPLES, max_delay);
            let read_pos = crate::dsp::rem_euclid_f32(
                self.pp_write_cursor as f32 - delay_samples_f,
                buf_len as f32,
            );
            let delayed_l = hermite_read_circular(buf_l, read_pos, buf_len);
            let delayed_r = hermite_read_circular(buf_r, read_pos, buf_len);

            let filtered_l = Self::filter_feedback_channel(
                &mut self.fb_lp_state,
                &mut self.fb_hp_state,
                delayed_l,
                0,
                fb_coeffs,
            );
            let filtered_r = Self::filter_feedback_channel(
                &mut self.fb_lp_state,
                &mut self.fb_hp_state,
                delayed_r,
                1,
                fb_coeffs,
            );

            let pp_l = mono_in + filtered_r * current_fb;
            let wp = self.pp_write_cursor % buf_len;
            buf_l[wp] = if pp_l.is_finite() { pp_l } else { 0.0 };
            let pp_r = filtered_l * current_fb;
            buf_r[wp] = if pp_r.is_finite() { pp_r } else { 0.0 };

            self.pp_write_cursor = (wp + 1) % buf_len;

            if channels >= DEFAULT_STEREO_CHANNELS {
                let l_idx = i * channels;
                let r_idx = l_idx + 1;
                let dry_l = out_raw[l_idx];
                let dry_r = out_raw[r_idx];
                let wet_l = delayed_l * cos_s + delayed_r * sin_s;
                let wet_r = delayed_r * cos_s + delayed_l * sin_s;
                out_raw[l_idx] = dry_l * (1.0 - current_mix) + wet_l * current_mix;
                out_raw[r_idx] = dry_r * (1.0 - current_mix) + wet_r * current_mix;
            } else {
                let idx = i * channels;
                let dry = out_raw[idx];
                let wet = f32::midpoint(delayed_l, delayed_r);
                out_raw[idx] = dry * (1.0 - current_mix) + wet * current_mix;
            }
        }
    }

    pub(super) fn process_granular_mode(
        &mut self,
        out_raw: &mut [f32],
        frames: usize,
        channels: usize,
        params: &ModeParams<'_>,
    ) {
        let grain_buf: &mut [f32] = if self.grain_buffer.is_empty() {
            &mut self.buffer
        } else {
            &mut self.grain_buffer
        };
        let buf_len = grain_buf.len();
        if buf_len == 0 {
            return;
        }
        let sample_rate = self.sample_rate;
        for i in 0..frames {
            let time = follow(&mut self.time_smoother, &params.time, i).max(0.0);
            let current_fb = follow(&mut self.feedback_smoother, &params.feedback, i)
                .clamp(0.0, MAX_GRANULAR_FEEDBACK);
            let current_mix = follow(&mut self.mix_smoother, &params.mix, i);
            let pitch = params
                .pitch
                .at(i)
                .clamp(-MAX_GRAIN_PITCH_SEMITONES, MAX_GRAIN_PITCH_SEMITONES);
            let grain_seconds = params
                .size
                .at(i)
                .clamp(MIN_GRAIN_SIZE_SECONDS, MAX_GRAIN_SIZE_SECONDS);
            if pitch != self.grain_pitch_ratio.0 {
                self.grain_pitch_ratio = (pitch, crate::fast_math::semitone_ratio(pitch));
            }
            let geometry = GrainGeometry {
                base_delay_samples: time * sample_rate,
                pitch_ratio: self.grain_pitch_ratio.1,
                grain_len_samples: grain_seconds * sample_rate,
            };

            let frame = out_raw.get(i * channels..(i + 1) * channels).unwrap_or(&[]);
            let input_mono = if frame.is_empty() {
                0.0
            } else {
                frame.iter().sum::<f32>() / frame.len() as f32
            };

            let wp = self.g_write_cursor % buf_len;
            // Both heads latch time/pitch/size at grain start and read behind the write head.
            let wet = self
                .grain_reader
                .read(grain_buf, wp, self.grain_phase, geometry);
            let fb_val = input_mono + wet * current_fb;
            grain_buf[wp] = if fb_val.is_finite() {
                crate::fast_math::fast_tanh(fb_val)
            } else {
                0.0
            };

            if let Some(frame) = out_raw.get_mut(i * channels..(i + 1) * channels) {
                for sample in frame {
                    *sample = *sample * (1.0 - current_mix) + wet * current_mix;
                }
            }

            self.grain_phase = advance_grain_phase(self.grain_phase, geometry.grain_len_samples);
            self.g_write_cursor = (wp + 1) % buf_len;
        }
    }

    pub(super) fn process_spring_mode(
        &mut self,
        out_raw: &mut [f32],
        frames: usize,
        channels: usize,
        params: &ModeParams<'_>,
    ) {
        let dispersion_coeff = (self.spread * SPRING_DISPERSION_SCALE)
            .clamp(MIN_SPRING_DISPERSION, MAX_SPRING_DISPERSION);
        let fb_coeffs = self.feedback_filter_coeffs();

        let stereo = channels >= DEFAULT_STEREO_CHANNELS;
        let spread_varies = stereo && !params.spread.is_constant();
        let (mut cos_s, mut sin_s) = if stereo {
            spread_gains(self.spread)
        } else {
            (0.0, 0.0)
        };
        let (buf_l, buf_r): (&mut [f32], &mut [f32]) =
            if !self.buffer_l.is_empty() && !self.buffer_r.is_empty() {
                (&mut self.buffer_l, &mut self.buffer_r)
            } else {
                let half = self.buffer.len() / DEFAULT_STEREO_CHANNELS;
                self.buffer[..half * DEFAULT_STEREO_CHANNELS].split_at_mut(half)
            };
        let buf_len = buf_l.len().min(buf_r.len());
        if buf_len == 0 {
            return;
        }
        let max_delay = (buf_len.saturating_sub(HERMITE_READ_TAIL_MARGIN)) as f32;

        for i in 0..frames {
            let current_time = follow(&mut self.time_smoother, &params.time, i);
            let current_fb = follow(&mut self.feedback_smoother, &params.feedback, i)
                .clamp(0.0, MAX_SPRING_FEEDBACK);
            let current_mix = follow(&mut self.mix_smoother, &params.mix, i).clamp(0.0, 1.0);
            if spread_varies {
                (cos_s, sin_s) = spread_gains(params.spread.at(i).clamp(0.0, 1.0));
            }

            let (in_l, in_r) = if channels >= DEFAULT_STEREO_CHANNELS {
                (out_raw[i * channels], out_raw[i * channels + 1])
            } else {
                (out_raw[i * channels], out_raw[i * channels])
            };

            let delay_samples_f =
                (current_time * self.sample_rate).clamp(MIN_PP_DELAY_SAMPLES, max_delay);
            let read_pos = crate::dsp::rem_euclid_f32(
                self.pp_write_cursor as f32 - delay_samples_f,
                buf_len as f32,
            );
            let raw_delayed_l = hermite_read_circular(buf_l, read_pos, buf_len);
            let raw_delayed_r = hermite_read_circular(buf_r, read_pos, buf_len);

            let mut disp_l = raw_delayed_l;
            for ap in &mut self.spring_ap_l {
                let y = -dispersion_coeff * disp_l + *ap;
                *ap = dispersion_coeff * y + disp_l;
                disp_l = if y.is_finite() { y } else { 0.0 };
            }

            let mut disp_r = raw_delayed_r;
            for ap in &mut self.spring_ap_r {
                let y = -dispersion_coeff * disp_r + *ap;
                *ap = dispersion_coeff * y + disp_r;
                disp_r = if y.is_finite() { y } else { 0.0 };
            }

            let filtered_l = Self::filter_feedback_channel(
                &mut self.fb_lp_state,
                &mut self.fb_hp_state,
                disp_l,
                0,
                fb_coeffs,
            );
            let filtered_r = Self::filter_feedback_channel(
                &mut self.fb_lp_state,
                &mut self.fb_hp_state,
                disp_r,
                1,
                fb_coeffs,
            );

            let sat_l = crate::fast_math::fast_tanh(filtered_l * SPRING_SATURATION_DRIVE);
            let sat_r = crate::fast_math::fast_tanh(filtered_r * SPRING_SATURATION_DRIVE);

            let fb_in_l = in_l
                + (sat_l * SPRING_DIRECT_FB_WEIGHT + sat_r * SPRING_CROSS_FB_WEIGHT) * current_fb;
            let fb_in_r = in_r
                + (sat_r * SPRING_DIRECT_FB_WEIGHT + sat_l * SPRING_CROSS_FB_WEIGHT) * current_fb;

            let wp = self.pp_write_cursor % buf_len;
            buf_l[wp] = if fb_in_l.is_finite() { fb_in_l } else { 0.0 };
            buf_r[wp] = if fb_in_r.is_finite() { fb_in_r } else { 0.0 };

            self.pp_write_cursor = (wp + 1) % buf_len;

            if channels >= DEFAULT_STEREO_CHANNELS {
                let l_idx = i * channels;
                let r_idx = l_idx + 1;
                let dry_l = out_raw[l_idx];
                let dry_r = out_raw[r_idx];
                let wet_l = disp_l * cos_s + disp_r * sin_s;
                let wet_r = disp_r * cos_s + disp_l * sin_s;
                out_raw[l_idx] = dry_l * (1.0 - current_mix) + wet_l * current_mix;
                out_raw[r_idx] = dry_r * (1.0 - current_mix) + wet_r * current_mix;
            } else {
                let idx = i * channels;
                let dry = out_raw[idx];
                let wet = f32::midpoint(disp_l, disp_r);
                out_raw[idx] = dry * (1.0 - current_mix) + wet * current_mix;
            }
        }
    }
}
