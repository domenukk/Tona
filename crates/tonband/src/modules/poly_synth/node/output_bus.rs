//! Polyphonic master output bus post-processing (spread width, tremolo, gain/pan smoothing,
//! DC blocking, and SIMD soft-clipping) for [`super::PolySynthNode`].

use super::{DC_CUTOFF_HZ, PolySynthNode};
use crate::{
    fast_math::FastMathExt, graph::buffers::audio_buffer::stereo_balance_gains,
    modules::poly_synth::voice::PolyVoice,
};

const STEREO_CH: usize = 2;

#[inline]
#[must_use]
fn sr_invariant_dc_pole(sample_rate: f32) -> f32 {
    libm::expf(-core::f32::consts::TAU * DC_CUTOFF_HZ / sample_rate.max(1.0))
}

impl PolySynthNode {
    #[must_use]
    pub(super) fn is_silent_for_smoother_snap(&self) -> bool {
        self.voices.iter().flatten().all(PolyVoice::is_finished)
    }

    pub(super) fn finalize_poly_output_bus(
        &mut self,
        out_raw: &mut [f32],
        frames: usize,
        channels: usize,
        any_voice_rendered: bool,
    ) {
        const SILENCE_EPS: f32 = 1.0e-9;
        const TREMOLO_MIN_DEPTH: f32 = 0.0001;
        const TREMOLO_MIN_RATE: f32 = 0.0001;
        const TREMOLO_MOD_SCALE: f32 = 0.45;
        const RECON_ALPHA: f32 = 1.0;

        if !any_voice_rendered
            && self
                .dc_x
                .iter()
                .chain(&self.dc_y)
                .all(|x| x.abs() < SILENCE_EPS)
            && self.lp_out[0][1].abs() < SILENCE_EPS
            && self.lp_out[1][1].abs() < SILENCE_EPS
        {
            self.gain_smoother.advance_by(frames);
            self.pan_smoother.advance_by(frames);
            self.dc_x = [0.0; STEREO_CH];
            self.dc_y = [0.0; STEREO_CH];
            self.lp_out = [[0.0; STEREO_CH]; STEREO_CH];
            return;
        }

        if channels == STEREO_CH {
            self.apply_stereo_spread_width(out_raw, frames);
        }

        let has_tremolo = self.state.tremolo_depth > TREMOLO_MIN_DEPTH
            && self.state.tremolo_rate > TREMOLO_MIN_RATE;
        if !has_tremolo
            && channels == STEREO_CH
            && self.gain_smoother.is_settled()
            && self.pan_smoother.is_settled()
        {
            self.finalize_poly_output_bus_settled_stereo(out_raw, frames);
            return;
        }

        let inv_sr = self.sample_rate.recip();
        let dc_pole = sr_invariant_dc_pole(self.sample_rate);
        for f in 0..frames {
            let tremolo_gain = if has_tremolo {
                let lfo = crate::fast_math::fast_sin(self.tremolo_phase * core::f32::consts::TAU);
                self.tremolo_phase += self.state.tremolo_rate * inv_sr;
                if self.tremolo_phase >= 1.0 {
                    self.tremolo_phase -= self.tremolo_phase.fast_floor();
                }
                1.0 - self.state.tremolo_depth * TREMOLO_MOD_SCALE * (1.0 - lfo)
            } else {
                1.0
            };
            let gain = self.gain_smoother.next_value() * tremolo_gain;
            let channel_gains = if channels == STEREO_CH {
                let (balance_l, balance_r) = stereo_balance_gains(self.pan_smoother.next_value());
                [gain * balance_l, gain * balance_r]
            } else {
                [gain; STEREO_CH]
            };
            for (c, channel_gain) in channel_gains.iter().enumerate().take(channels) {
                let idx = f * channels + c;
                let in_val = out_raw[idx] * channel_gain;
                let out_val = in_val - self.dc_x[c] + dc_pole * self.dc_y[c];
                self.dc_x[c] = in_val;
                let clean_val = if out_val.is_finite() { out_val } else { 0.0 };
                self.dc_y[c] = clean_val;
                let clipped = crate::dsp::soft_clip(clean_val);
                self.lp_out[c][0] += RECON_ALPHA * (clipped - self.lp_out[c][0]);
                self.lp_out[c][1] += RECON_ALPHA * (self.lp_out[c][0] - self.lp_out[c][1]);
                out_raw[idx] = self.lp_out[c][1];
            }
        }
    }

    fn finalize_poly_output_bus_settled_stereo(&mut self, out_raw: &mut [f32], frames: usize) {
        let dc_pole = sr_invariant_dc_pole(self.sample_rate);
        let gain = self.gain_smoother.current_value;
        let (bal_l, bal_r) = stereo_balance_gains(self.pan_smoother.current_value);
        let gain_l = gain * bal_l;
        let gain_r = gain * bal_r;
        let [mut dc_x0, mut dc_x1] = self.dc_x;
        let [mut dc_y0, mut dc_y1] = self.dc_y;
        let total_samples = (frames * STEREO_CH).min(out_raw.len());
        for frame in out_raw[..total_samples].as_chunks_mut::<STEREO_CH>().0 {
            let in0 = frame[0] * gain_l;
            let out0 = in0 - dc_x0 + dc_pole * dc_y0;
            dc_x0 = in0;
            let clean0 = if out0.is_finite() { out0 } else { 0.0 };
            dc_y0 = clean0;
            frame[0] = clean0;

            let in1 = frame[1] * gain_r;
            let out1 = in1 - dc_x1 + dc_pole * dc_y1;
            dc_x1 = in1;
            let clean1 = if out1.is_finite() { out1 } else { 0.0 };
            dc_y1 = clean1;
            frame[1] = clean1;
        }
        self.dc_x = [dc_x0, dc_x1];
        self.dc_y = [dc_y0, dc_y1];
        Self::soft_clip_poly_bus(&mut out_raw[..total_samples]);
        if total_samples >= STEREO_CH {
            let l_last = out_raw[total_samples - STEREO_CH];
            let r_last = out_raw[total_samples - 1];
            self.lp_out = [[l_last, l_last], [r_last, r_last]];
        }
    }

    #[inline]
    fn soft_clip_poly_bus(samples: &mut [f32]) {
        #[cfg(feature = "simd")]
        {
            const SIMD_CHUNK: usize = 8;
            let (chunks, rem) = samples.as_chunks_mut::<SIMD_CHUNK>();
            for chunk in chunks {
                *chunk = crate::dsp::soft_clip_vec(wide::f32x8::new(*chunk)).into();
            }
            for s in rem {
                *s = crate::dsp::soft_clip(*s);
            }
        }
        #[cfg(not(feature = "simd"))]
        {
            for s in samples {
                *s = crate::dsp::soft_clip(*s);
            }
        }
    }

    /// Applies clean Mid/Side width scaling when `unison == 0.0` and collapses `spread == 0.0` to
    /// exact centered mono (`L == R`), without static Haas or all-pass comb-filter phase smear.
    fn apply_stereo_spread_width(&self, out_raw: &mut [f32], frames: usize) {
        const HALF: f32 = 0.5;
        const SPREAD_EPS: f32 = 1.0e-6;

        let spread = self.state.stereo_spread.clamp(0.0, 1.0);
        let total = (frames * STEREO_CH).min(out_raw.len());
        if spread <= SPREAD_EPS {
            for frame in out_raw[..total].as_chunks_mut::<STEREO_CH>().0 {
                let mid = HALF * (frame[0] + frame[1]);
                frame[0] = mid;
                frame[1] = mid;
            }
            return;
        }
        if self.state.unison > 0.0 || (spread - 1.0).abs() <= SPREAD_EPS {
            return;
        }
        for frame in out_raw[..total].as_chunks_mut::<STEREO_CH>().0 {
            let mid = HALF * (frame[0] + frame[1]);
            let side = HALF * (frame[0] - frame[1]) * spread;
            frame[0] = mid + side;
            frame[1] = mid - side;
        }
    }
}
