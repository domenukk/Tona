// Only the cfg-gated `time_stretch` submodule re-imports this via `super::`.
#[cfg(feature = "time-stretch")]
use super::FastMathExt;
use super::{LoopMode, ProcessContext, SamplerNode, SamplerNodeInputs, SamplerNodeOutputsWriter};
use crate::dsp::{FilterType, hermite_interp};

mod disk_playback;
mod ram_playback;
#[cfg(feature = "time-stretch")]
mod time_stretch;

pub(crate) mod types;
pub(crate) mod voice_processing;

pub(crate) use types::*;

const PAN_MIN: f32 = -1.0;
const PAN_MAX: f32 = 1.0;

pub(super) fn collect_clamped_midi_events(
    dst: &mut alloc::vec::Vec<crate::events::TimedMidiEvent>,
    src: &[crate::events::TimedMidiEvent],
) {
    dst.clear();
    for &ev in src {
        if dst.len() < crate::dsp::sub_block_slicer::MAX_EVENTS_PER_BLOCK {
            dst.push(ev);
        } else {
            let mut len = dst.len();
            crate::dsp::sub_block_slicer::push_clamped_event_preserving_releases(
                dst.as_mut_slice(),
                &mut len,
                ev,
            );
        }
    }
}

impl SamplerNode {
    /// Queue a `StreamStall` status update whenever the disk-stream starvation
    /// state of the playing voices changes.
    fn report_stream_stall(&mut self) {
        let stalled = self
            .voices
            .iter()
            .any(crate::modules::sampler::state::SamplerVoice::is_stream_starved);
        if stalled != self.stream_stalled {
            self.stream_stalled = stalled;
            self.status_updates
                .push_back(crate::status::StatusUpdate::StreamStall(stalled));
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: SamplerNodeInputs,
        outputs: &mut SamplerNodeOutputsWriter,
        frames: usize,
        pool: &mut crate::graph::AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        if let Some(backend) = &mut self.backend {
            for _ in 0..2 {
                if backend.tick() != crate::modules::sampler::backend::TickResult::WorkDone {
                    break;
                }
            }
        }

        self.drain_voice_queues();

        let out_channels = context.channels.max(1);

        let new_sr = crate::fast_math::sample_rate_f32(context.sample_rate);
        if (self.engine_sample_rate - new_sr).abs() > f32::EPSILON
            || !self.engine_sample_rate.is_finite()
        {
            update_smoother_time_constant_f32(
                &mut self.scratch.volume_smoother,
                super::OUTPUT_PARAM_SMOOTH_TIME_S,
                new_sr,
            );
            update_smoother_time_constant_f32(
                &mut self.scratch.pan_smoother,
                super::OUTPUT_PARAM_SMOOTH_TIME_S,
                new_sr,
            );
        }
        self.engine_sample_rate = new_sr;
        self.current_time += frames as i64;

        let pitch_in = inputs.pitch;
        let cutoff_in = inputs.cutoff;
        let res_in = inputs.res;
        self.speed = inputs.speed.base();
        let speed_in = self.speed;
        let record_in = inputs.record_in;

        self.record_audio_input(record_in.as_ref());

        let input_midi = inputs.midi.as_ref().map_or(&[][..], |m| m.as_vec());
        let target_pitch = pitch_in.unwrap_or(0.0) + self.pitch_offset + self.pitch_cents / 100.0;
        if input_midi.iter().any(
            |ev| matches!(ev.event, crate::MidiEvent::NoteOn { velocity, .. } if velocity > 0.0),
        ) {
            self.pitch_smoother.set_immediate(target_pitch);
        } else {
            self.pitch_smoother.set_target(target_pitch);
        }
        if (self.cutoff - self.last_cutoff_param).abs() > f32::EPSILON {
            self.midi_cutoff_override = None;
            self.last_cutoff_param = self.cutoff;
        }
        let base_cutoff = self
            .midi_cutoff_override
            .unwrap_or_else(|| normalized_cutoff(self.cutoff));
        self.cutoff_smoother
            .set_target(cutoff_in.unwrap_or(1.0) * base_cutoff);
        if (self.resonance - self.last_res_param).abs() > f32::EPSILON {
            self.midi_res_override = None;
            self.last_res_param = self.resonance;
        }
        self.res_smoother
            .set_target(res_in.unwrap_or(0.0) + self.midi_res_override.unwrap_or(self.resonance));

        self.resolve_parameter_indices(context);

        let param_pitch = self
            .pitch_idx
            .and_then(|idx| context.get_parameter_slice_by_idx(idx));
        let param_cutoff = self
            .cutoff_idx
            .and_then(|idx| context.get_parameter_slice_by_idx(idx));
        let param_res = self
            .res_idx
            .and_then(|idx| context.get_parameter_slice_by_idx(idx));

        let vol_target = inputs.volume.base();
        let pan_target = inputs.pan.base().clamp(PAN_MIN, PAN_MAX);
        if self.scratch.smoother_initialized {
            self.scratch.volume_smoother.set_target(vol_target);
            self.scratch.pan_smoother.set_target(pan_target);
        } else {
            self.scratch.volume_smoother.set_immediate(vol_target);
            self.scratch.pan_smoother.set_immediate(pan_target);
            self.scratch.smoother_initialized = true;
        }
        if inputs.volume.is_constant() {
            self.volume = vol_target;
        }
        let saved_pan = if inputs.pan.is_constant() {
            pan_target
        } else {
            self.pan
        };

        let any_voice_playing = self.voices.iter().any(|v| v.playing);
        let any_fadeout_playing = self
            .stolen_fadeout_voices
            .iter()
            .any(|s| s.as_ref().is_some_and(|v| v.playing && !v.env.is_idle()));

        // Zero-voice fast path: advance smoothers in O(1) and return a silent AudioBuffer without
        // touching `as_raw_mut()` or evaluating filter coefficient chunks.
        if input_midi.is_empty() && !any_voice_playing && !any_fadeout_playing {
            if let Some(slice_p) = param_pitch.filter(|s| s.len() >= frames && frames > 0) {
                for &sp in &slice_p[..frames] {
                    self.pitch_smoother
                        .set_target(sp + self.pitch_offset + self.pitch_cents / 100.0);
                    let _p = self.pitch_smoother.process();
                }
            } else {
                self.pitch_smoother.advance_n(frames);
            }
            if let Some(slice_c) = param_cutoff.filter(|s| s.len() >= frames && frames > 0) {
                let norm_c = self
                    .midi_cutoff_override
                    .unwrap_or_else(|| normalized_cutoff(self.cutoff));
                for &sc in &slice_c[..frames] {
                    self.cutoff_smoother.set_target(sc * norm_c);
                    let _c = self.cutoff_smoother.process();
                }
            } else {
                self.cutoff_smoother.advance_n(frames);
            }
            if let Some(slice_r) = param_res.filter(|s| s.len() >= frames && frames > 0) {
                let base_r = self.midi_res_override.unwrap_or(self.resonance);
                for &sr in &slice_r[..frames] {
                    self.res_smoother.set_target(sr + base_r);
                    let _r = self.res_smoother.process();
                }
            } else {
                self.res_smoother.advance_n(frames);
            }
            if inputs.volume.is_constant() {
                self.scratch.volume_smoother.advance_n(frames);
            } else if frames > 0 {
                self.scratch
                    .volume_smoother
                    .set_immediate(inputs.volume.at(frames - 1));
            }
            if inputs.pan.is_constant() {
                self.scratch.pan_smoother.advance_n(frames);
            } else if frames > 0 {
                self.scratch
                    .pan_smoother
                    .set_immediate(inputs.pan.at(frames - 1).clamp(PAN_MIN, PAN_MAX));
            }
            self.pan = saved_pan;
            self.report_stream_stall();
            if let Some(rec) = record_in {
                pool.return_audio_buffer(rec);
            }
            if let Some(midi) = inputs.midi {
                pool.return_midi_buffer(midi);
            }
            let mut out_buf = pool.get_audio_buffer(frames, out_channels);
            out_buf.make_silent();
            outputs.set_out(out_buf, pool);
            return;
        }

        let mut out_buf = pool.get_audio_buffer(frames, out_channels);
        out_buf.fill(0.0);
        let out_raw = out_buf.as_raw_mut();

        let mut midi_sort_buf = core::mem::take(&mut self.scratch.midi_sort_scratch);
        midi_sort_buf.clear();
        if !input_midi.is_empty() && frames > 0 {
            collect_clamped_midi_events(&mut midi_sort_buf, input_midi);
            crate::dsp::sub_block_slicer::sort_midi_events_in_place(&mut midi_sort_buf, frames);
        }

        let chunk_size = 128;
        let mut p_offs_buf = core::mem::take(&mut self.scratch.p_offs);
        let mut c_vals_buf = core::mem::take(&mut self.scratch.c_vals);
        let mut r_vals_buf = core::mem::take(&mut self.scratch.r_vals);
        let mut ks_buf = core::mem::take(&mut self.scratch.ks);
        let mut gs_buf = core::mem::take(&mut self.scratch.gs);
        let mut a1s_buf = core::mem::take(&mut self.scratch.a1s);
        let mut a2s_buf = core::mem::take(&mut self.scratch.a2s);
        let mut a3s_buf = core::mem::take(&mut self.scratch.a3s);
        let mut ladder_factors_buf = core::mem::take(&mut self.scratch.ladder_factors);

        self.pan = 0.0;

        for slice in crate::dsp::sub_block_slicer::SubBlockSlicer::new(&midi_sort_buf, frames) {
            self.handle_midi_events_at_slice(slice.events_at_start);
            if slice.is_empty() {
                continue;
            }

            for chunk_start in (slice.start_frame..slice.end_frame).step_by(chunk_size) {
                let chunk_frames = (slice.end_frame - chunk_start).min(chunk_size);

                let p_offs = &mut p_offs_buf[..chunk_frames];
                let c_vals = &mut c_vals_buf[..chunk_frames];
                let r_vals = &mut r_vals_buf[..chunk_frames];
                let ks = &mut ks_buf[..chunk_frames];
                let gs = &mut gs_buf[..chunk_frames];
                let a1s = &mut a1s_buf[..chunk_frames];
                let ladder_factors = &mut ladder_factors_buf[..chunk_frames];
                let a2s = &mut a2s_buf[..chunk_frames];
                let a3s = &mut a3s_buf[..chunk_frames];

                for i in 0..chunk_frames {
                    let global_i = chunk_start + i;
                    if let Some(slice_p) = param_pitch {
                        let target =
                            slice_p[global_i] + self.pitch_offset + self.pitch_cents / 100.0;
                        self.pitch_smoother.set_target(target);
                    }
                    p_offs[i] = self.pitch_smoother.process();

                    if let Some(slice_c) = param_cutoff {
                        let base_c = self
                            .midi_cutoff_override
                            .unwrap_or_else(|| normalized_cutoff(self.cutoff));
                        let target = slice_c[global_i] * base_c;
                        self.cutoff_smoother.set_target(target);
                    }
                    c_vals[i] = self.cutoff_smoother.process();

                    if let Some(slice_r) = param_res {
                        let target =
                            slice_r[global_i] + self.midi_res_override.unwrap_or(self.resonance);
                        self.res_smoother.set_target(target);
                    }
                    r_vals[i] = self.res_smoother.process();
                }

                self.calculate_filter_coefficients(
                    chunk_frames,
                    c_vals,
                    r_vals,
                    &mut FilterCoeffsMut {
                        gs,
                        ks,
                        a1s,
                        a2s,
                        a3s,
                        ladder_factors,
                    },
                );

                #[cfg(feature = "time-stretch")]
                let mut vocoder_done = [false; 64];
                #[cfg(not(feature = "time-stretch"))]
                let vocoder_done = [false; 64];

                let mut voice_pitch_factors = [1.0_f32; 64];
                self.calculate_voice_pitch_factors(
                    p_offs[0],
                    &vocoder_done,
                    &mut voice_pitch_factors,
                );
                self.decay_voice_glide_offsets(chunk_frames);

                #[cfg(feature = "time-stretch")]
                let any_vocoder_voice = SamplerTimeStretchMode::from_param(self.time_stretch)
                    == SamplerTimeStretchMode::Warp
                    || self.voices.iter().any(|v| {
                        v.playing
                            && v.clip_env
                                .stretch_override
                                .is_some_and(super::clip_engine::ClipStretchOverride::uses_vocoder)
                    });
                #[cfg(feature = "time-stretch")]
                if any_vocoder_voice {
                    self.process_time_stretch_voices(TimeStretchVoiceArgs {
                        chunk_frames,
                        chunk_start,
                        c_vals,
                        r_vals,
                        coeffs: &FilterCoeffs {
                            gs,
                            ks,
                            a1s,
                            a2s,
                            a3s,
                            ladder_factors,
                        },
                        out_channels,
                        out_raw,
                        bpm: context.transport.bpm,
                        vocoder_done: &mut vocoder_done,
                        voice_pitch_factors: &voice_pitch_factors,
                        context,
                    });
                }

                self.process_standard_voices(StandardVoiceArgs {
                    chunk_frames,
                    chunk_start,
                    c_vals,
                    r_vals,
                    coeffs: &FilterCoeffs {
                        gs,
                        ks,
                        a1s,
                        a2s,
                        a3s,
                        ladder_factors,
                    },
                    out_channels,
                    out_raw,

                    vocoder_done: &vocoder_done,
                    voice_pitch_factors: &voice_pitch_factors,
                    speed_in,
                    context,
                });
            }
        }
        midi_sort_buf.clear();
        self.scratch.midi_sort_scratch = midi_sort_buf;
        self.pan = saved_pan;
        self.scratch.p_offs = p_offs_buf;
        self.scratch.c_vals = c_vals_buf;
        self.scratch.r_vals = r_vals_buf;
        self.scratch.ks = ks_buf;
        self.scratch.a1s = a1s_buf;
        self.scratch.a2s = a2s_buf;
        self.scratch.a3s = a3s_buf;
        self.scratch.gs = gs_buf;
        self.scratch.ladder_factors = ladder_factors_buf;
        self.report_stream_stall();

        Self::apply_output_volume_and_pan(
            out_raw,
            frames,
            out_channels,
            inputs.volume,
            inputs.pan,
            (
                &mut self.scratch.volume_smoother,
                &mut self.scratch.pan_smoother,
            ),
        );

        if let Some(rec) = record_in {
            pool.return_audio_buffer(rec);
        }
        if let Some(midi) = inputs.midi {
            pool.return_midi_buffer(midi);
        }
        outputs.set_out(out_buf, pool);
    }

    fn apply_output_volume_and_pan(
        out_raw: &mut [f32],
        frames: usize,
        out_channels: usize,
        volume: crate::graph::Param<'_>,
        pan: crate::graph::Param<'_>,
        (volume_smoother, pan_smoother): (
            &mut crate::dsp::ParameterSmoother,
            &mut crate::dsp::ParameterSmoother,
        ),
    ) {
        const PAN_CENTER_OFFSET: f32 = 1.0;
        const STEREO_MIN_CHANNELS: usize = 2;
        const LEFT_CH: usize = 0;
        const RIGHT_CH: usize = 1;
        const UNITY_VOLUME: f32 = 1.0;
        const CENTER_PAN_EPS: f32 = 1.0e-7;

        let static_vol = volume.is_constant();
        let static_pan = pan.is_constant();
        if static_vol
            && static_pan
            && volume_smoother.is_settled()
            && pan_smoother.is_settled()
            && (volume_smoother.current - UNITY_VOLUME).abs() <= f32::EPSILON
            && (out_channels < STEREO_MIN_CHANNELS || pan_smoother.current.abs() <= CENTER_PAN_EPS)
        {
            return;
        }

        let apply_stereo_pan = out_channels >= STEREO_MIN_CHANNELS
            && (!static_pan
                || !pan_smoother.is_settled()
                || pan_smoother.current.abs() > CENTER_PAN_EPS);
        if !apply_stereo_pan && static_pan {
            pan_smoother.advance_n(frames);
        }

        for i in 0..frames {
            let vol = if static_vol {
                volume_smoother.process()
            } else {
                let v = volume.at(i);
                volume_smoother.set_immediate(v);
                v
            };
            if apply_stereo_pan {
                let p = if static_pan {
                    pan_smoother.process().clamp(PAN_MIN, PAN_MAX)
                } else {
                    let v = pan.at(i).clamp(PAN_MIN, PAN_MAX);
                    pan_smoother.set_immediate(v);
                    v
                };
                let angle = (p + PAN_CENTER_OFFSET) * core::f32::consts::FRAC_PI_4;
                let pan_l = core::f32::consts::SQRT_2 * crate::fast_math::fast_cos(angle);
                let pan_r = core::f32::consts::SQRT_2 * crate::fast_math::fast_sin(angle);
                let base = i * out_channels;
                if base + RIGHT_CH < out_raw.len() {
                    out_raw[base + LEFT_CH] *= vol * pan_l;
                    out_raw[base + RIGHT_CH] *= vol * pan_r;
                }
                for ch in STEREO_MIN_CHANNELS..out_channels {
                    let idx = base + ch;
                    if idx < out_raw.len() {
                        out_raw[idx] *= vol;
                    }
                }
            } else {
                for ch in 0..out_channels {
                    let idx = i * out_channels + ch;
                    if idx < out_raw.len() {
                        out_raw[idx] *= vol;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_q32;
