//! Momentary performance punch-in FX, real zero-allocation master bus punch-in DSP,
//! live loop boundary wrapping, and 60 FPS telemetry capture (`M39.7`).

use super::{
    AudioRuntime, MasterPunchInFxProcessor, PunchInFxKind, RuntimeTelemetryFrame,
    TELEMETRY_SCOPE_SAMPLES, TELEMETRY_SPECTRUM_BINS, Vec, compute_spectrum, vec,
};

#[inline]
#[must_use]
fn wrap_beat_into_loop(beat: f64, loop_start: f64, loop_len: f64) -> f64 {
    let rel = beat - loop_start;
    let rem = rel - libm::floor(rel / loop_len) * loop_len;
    let wrapped = loop_start + rem;
    if (wrapped - (loop_start + loop_len)).abs() < 1.0e-6 {
        loop_start
    } else {
        wrapped
    }
}

impl AudioRuntime {
    /// Triggers or releases a momentary live performance punch-in FX pad (`fx`) via the dedicated
    /// post-mix [`MasterPunchInFxProcessor`], preserving every track node's own parameters and
    /// `locked_param_baselines` untouched.
    pub fn trigger_momentary_punch_in(&mut self, fx: PunchInFxKind, active: bool, intensity: f32) {
        let sr = self.sample_rate;
        let proc = self
            .momentary_punch_in_fx
            .get_or_insert_with(|| alloc::boxed::Box::new(MasterPunchInFxProcessor::new(sr)));
        proc.set_pad(fx, active, intensity);
    }

    /// Resolves the active live loop bounds `(start_beat, end_beat)` from `loop_override` or
    /// the compiled graph's `loop_region_beats` / `loop_length_beats`.
    #[must_use]
    pub fn effective_live_loop_bounds(
        &self,
        loop_override: Option<(f64, f64)>,
    ) -> Option<(f64, f64)> {
        if let Some((s, e)) = loop_override
            && e > s + 1e-6
        {
            return Some((s.max(0.0), e));
        }
        let g = self.current_graph.as_ref()?;
        if g.loop_enabled
            && let Some((s, e)) = g.loop_region_beats
            && e > s + 1e-6
        {
            return Some((s.max(0.0), e));
        }
        if g.loop_length_beats > 1e-6 {
            Some((0.0, g.loop_length_beats))
        } else {
            None
        }
    }

    /// Wraps `current_beat` and resets `next_event_idx` when live playback reaches the loop end
    /// so continuous live playback loops seamlessly forever without dropping active voices or tails.
    pub fn wrap_live_loop_if_needed(&mut self) {
        let Some((loop_start, loop_end)) = self.effective_live_loop_bounds(None) else {
            return;
        };
        let loop_len = loop_end - loop_start;
        if loop_len > 0.0 && (self.current_beat < loop_start || self.current_beat >= loop_end) {
            if self.current_beat >= loop_end {
                self.flush_loop_boundary_note_offs(loop_end);
                self.commit_pending_quantized_events_if_due(true);
            }
            let wrapped = wrap_beat_into_loop(self.current_beat, loop_start, loop_len);
            self.current_beat = wrapped;
            self.next_event_idx = self
                .sorted_events
                .partition_point(|ev| ev.time_in_beats < wrapped - 1e-6);
            self.sync_voice_state_for_loop_wrap(wrapped);
            self.metronome_sample_pos = super::super::beat_to_metronome_sample_pos(
                wrapped,
                self.sample_rate,
                self.bpm.max(20.0) * self.audio_pll.rate_ratio(),
            );
            self.sync_engine_transport();
        }
    }

    /// Renders `output_l` and `output_r` with sample-exact loop boundary splitting so that
    /// crossing `loop_end` within a block wraps cleanly to `loop_start` (`0.0`) without skipping
    /// downbeat events at `loop_start`.
    pub fn process_live_looping(
        &mut self,
        output_l: &mut [f32],
        output_r: &mut [f32],
        loop_override: Option<(f64, f64)>,
    ) {
        let total_frames = output_l.len().min(output_r.len());
        if total_frames == 0 {
            return;
        }
        let Some((loop_start, loop_end)) = self.effective_live_loop_bounds(loop_override) else {
            self.process(&mut output_l[..total_frames], &mut output_r[..total_frames]);
            return;
        };
        let loop_len = (loop_end - loop_start).max(0.25);

        if self.current_beat < loop_start || self.current_beat >= loop_end - 1e-9 {
            if self.current_beat >= loop_end - 1e-9 {
                self.flush_loop_boundary_note_offs(loop_end);
                self.commit_pending_quantized_events_if_due(true);
            }
            self.current_beat = wrap_beat_into_loop(self.current_beat, loop_start, loop_len);
            self.next_event_idx = self
                .sorted_events
                .partition_point(|ev| ev.time_in_beats < self.current_beat - 1e-6);
            self.sync_voice_state_for_loop_wrap(self.current_beat);
            self.metronome_sample_pos = super::super::beat_to_metronome_sample_pos(
                self.current_beat,
                self.sample_rate,
                self.bpm.max(20.0) * self.audio_pll.rate_ratio(),
            );
            self.sync_engine_transport();
        }

        let mut offset = 0usize;
        while offset < total_frames {
            let remaining = total_frames - offset;
            let rate_ratio = self.audio_pll.rate_ratio().max(0.25);
            let beats_per_sec = (self.bpm.max(20.0) / 60.0) * rate_ratio;
            let rem_beats = self.frames_to_beats(remaining, beats_per_sec);

            if self.current_beat + rem_beats >= loop_end - 1e-9 {
                let beats_to_end = (loop_end - self.current_beat).max(0.0);
                let frames_to_end =
                    libm::round((beats_to_end / beats_per_sec) * f64::from(self.sample_rate))
                        as usize;
                let pre_wrap_frames = frames_to_end.min(remaining);
                if pre_wrap_frames > 0 {
                    self.process(
                        &mut output_l[offset..offset + pre_wrap_frames],
                        &mut output_r[offset..offset + pre_wrap_frames],
                    );
                    offset += pre_wrap_frames;
                }
                self.flush_loop_boundary_note_offs(loop_end);
                self.commit_pending_quantized_events_if_due(true);
                self.current_beat = loop_start;
                self.next_event_idx = self
                    .sorted_events
                    .partition_point(|ev| ev.time_in_beats < loop_start - 1e-6);
                self.sync_voice_state_for_loop_wrap(loop_start);
                self.metronome_sample_pos = super::super::beat_to_metronome_sample_pos(
                    loop_start,
                    self.sample_rate,
                    self.bpm.max(20.0) * rate_ratio,
                );
                self.sync_engine_transport();
                if pre_wrap_frames == 0 && offset < total_frames {
                    let step = remaining.min(256);
                    self.process(
                        &mut output_l[offset..offset + step],
                        &mut output_r[offset..offset + step],
                    );
                    offset += step;
                }
            } else {
                self.process(
                    &mut output_l[offset..offset + remaining],
                    &mut output_r[offset..offset + remaining],
                );
                offset += remaining;
            }
        }
    }

    /// Renders `frames` stereo audio samples on the live `AudioRuntime` and returns `(left, right)`.
    pub fn render_live_block(&mut self, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let count = frames.max(1);
        let mut left = vec![0.0_f32; count];
        let mut right = vec![0.0_f32; count];
        if !self.is_running {
            self.play();
        }
        self.process_live_looping(&mut left, &mut right, None);
        (left, right)
    }

    /// Captures a real-time 60 FPS telemetry snapshot from the latest rendered stereo buffers
    /// and internal scope/spectrum state.
    #[must_use]
    pub fn capture_telemetry_frame(
        &self,
        last_left: &[f32],
        last_right: &[f32],
    ) -> RuntimeTelemetryFrame {
        let frames = last_left.len().min(last_right.len());
        let mut peak_l = 0.0_f32;
        let mut peak_r = 0.0_f32;
        let mut sum_sq_l = 0.0_f64;
        let mut sum_sq_r = 0.0_f64;
        let mut sum_lr = 0.0_f64;

        let (l_src, r_src, n_frames) = if frames > 0 {
            (&last_left[..frames], &last_right[..frames], frames)
        } else {
            let bf = self.scope_buffer_l.len().min(self.scope_buffer_r.len());
            (&self.scope_buffer_l[..bf], &self.scope_buffer_r[..bf], bf)
        };
        for i in 0..n_frames {
            let l = l_src[i];
            let r = r_src[i];
            peak_l = peak_l.max(l.abs());
            peak_r = peak_r.max(r.abs());
            sum_sq_l += f64::from(l) * f64::from(l);
            sum_sq_r += f64::from(r) * f64::from(r);
            sum_lr += f64::from(l) * f64::from(r);
        }

        let denom_n = if frames > 0 {
            frames as f64
        } else {
            self.scope_buffer.len().max(1) as f64
        };
        let rms_l = (sum_sq_l / denom_n).sqrt() as f32;
        let rms_r = (sum_sq_r / denom_n).sqrt() as f32;
        let corr_denom = (sum_sq_l * sum_sq_r).sqrt();
        let phase_correlation = if corr_denom > 1e-12 {
            (sum_lr / corr_denom).clamp(-1.0, 1.0) as f32
        } else {
            1.0
        };

        // Build 128-point scope waveform (mono + true stereo L/R)
        let mut scope_samples = vec![0.0_f32; TELEMETRY_SCOPE_SAMPLES];
        let mut scope_samples_l = vec![0.0_f32; TELEMETRY_SCOPE_SAMPLES];
        let mut scope_samples_r = vec![0.0_f32; TELEMETRY_SCOPE_SAMPLES];
        if frames > 0 {
            for idx in 0..TELEMETRY_SCOPE_SAMPLES {
                let src_idx = (idx * frames) / TELEMETRY_SCOPE_SAMPLES;
                let l = last_left[src_idx];
                let r = last_right[src_idx];
                scope_samples[idx] = f32::midpoint(l, r);
                scope_samples_l[idx] = l;
                scope_samples_r[idx] = r;
            }
        } else if !self.scope_buffer.is_empty() {
            let len = self.scope_buffer.len();
            for idx in 0..TELEMETRY_SCOPE_SAMPLES {
                let src_idx = (self.scope_write_idx + (idx * len) / TELEMETRY_SCOPE_SAMPLES) % len;
                scope_samples[idx] = self.scope_buffer[src_idx];
                if src_idx < self.scope_buffer_l.len() {
                    scope_samples_l[idx] = self.scope_buffer_l[src_idx];
                }
                if src_idx < self.scope_buffer_r.len() {
                    scope_samples_r[idx] = self.scope_buffer_r[src_idx];
                }
            }
        }

        // Compute 64-bin FFT magnitude spectrum normalized to perceptual dBFS [0.0, 1.0]
        let mut spectrum_bins = vec![0.0_f32; TELEMETRY_SPECTRUM_BINS];
        if frames > 0 {
            let mut scratch_spec =
                vec![0.0_f32; TELEMETRY_SPECTRUM_BINS.max(self.spectrum_buffer.len())];
            let fft_src = if self.scope_buffer_l.len() > last_left.len()
                && self.scope_buffer_l.iter().any(|&s| s.abs() > 1.0e-5)
            {
                self.scope_buffer_l.as_slice()
            } else {
                last_left
            };
            compute_spectrum(&mut scratch_spec, fft_src);
            let spec_len = scratch_spec.len();
            for (idx, slot) in spectrum_bins.iter_mut().enumerate() {
                let mag = scratch_spec[(idx * spec_len) / TELEMETRY_SPECTRUM_BINS];
                *slot = if mag > 1.0e-5 {
                    ((20.0 * libm::log10f(mag) + 66.0) / 54.0).clamp(0.0, 1.0)
                } else {
                    0.0
                };
            }
        } else if !self.spectrum_buffer.is_empty() {
            let spec_len = self.spectrum_buffer.len();
            for (idx, slot) in spectrum_bins.iter_mut().enumerate() {
                *slot = self.spectrum_buffer[(idx * spec_len) / TELEMETRY_SPECTRUM_BINS];
            }
        }

        let loop_length_beats = self
            .current_graph
            .as_ref()
            .map_or(16.0, |g| g.loop_length_beats.max(4.0));
        let wrapped_beat = if loop_length_beats > 0.0 {
            self.current_beat % loop_length_beats
        } else {
            self.current_beat
        };
        let active_section = self.current_graph.as_ref().and_then(|g| {
            g.sections
                .iter()
                .find(|(_, (s, d))| wrapped_beat >= *s && wrapped_beat < *s + *d)
                .map(|(name, _)| name.clone())
        });
        let mean_sq = f64::midpoint(f64::from(rms_l).powi(2), f64::from(rms_r).powi(2));
        let lufs = if mean_sq > 1e-10 {
            (-0.691 + 10.0 * libm::log10(mean_sq)).clamp(-70.0, 6.0) as f32
        } else {
            -70.0
        };
        let active_nodes = self.context.state.nodes.iter().flatten().count() as f32;
        let beat_wall_ms = (60_000.0 / self.bpm.max(20.0)).max(1.0);
        let cpu_load_percent = if !self.is_running {
            0.5
        } else if self.ewma_ms_per_beat_render > 0.0 {
            (((self.ewma_ms_per_beat_render / beat_wall_ms) * 100.0) as f32).clamp(0.5, 100.0)
        } else {
            (active_nodes * 1.8).clamp(2.5, 95.0)
        };

        let active_source_spans = if !self.is_running {
            Vec::new()
        } else if !self.active_span_index.is_empty() {
            self.active_span_index.query_at_beat(wrapped_beat)
        } else {
            self.current_graph
                .as_ref()
                .map_or_else(Vec::new, |g| g.active_source_spans_at_beat(wrapped_beat))
        };

        RuntimeTelemetryFrame {
            current_beat: self.current_beat,
            bpm: self.bpm,
            is_running: self.is_running,
            loop_length_beats,
            active_section,
            peak_l,
            peak_r,
            rms_l,
            rms_r,
            phase_correlation,
            integrated_lufs: lufs,
            short_term_lufs: lufs,
            cpu_load_percent,
            scope_samples,
            scope_samples_l,
            scope_samples_r,
            spectrum_bins,
            active_modulations: self.active_modulations.clone(),
            track_peaks: self.capture_node_track_peaks(),
            active_source_spans,
        }
    }

    /// Renders stereo audio through `session_launcher` (independent per-track Session clips,
    /// quantized launches, follow actions, and stopped tracks) followed by the zero-allocation
    /// post-mix `master_punch_in` processor (`M39.7`).
    pub fn process_live_session_and_punch_in(
        &mut self,
        session_launcher: &mut super::LiveSessionLauncher,
        master_punch_in: &mut super::MasterPunchInFxProcessor,
        output_l: &mut [f32],
        output_r: &mut [f32],
        loop_override: Option<(f64, f64)>,
    ) {
        let frames = output_l.len().min(output_r.len());
        if frames == 0 {
            return;
        }
        let block_start_beat = self.current_beat;
        session_launcher.process_block(
            self,
            &mut output_l[..frames],
            &mut output_r[..frames],
            loop_override,
        );
        master_punch_in.process_stereo(
            &mut output_l[..frames],
            &mut output_r[..frames],
            self.bpm,
            block_start_beat,
        );
    }
}
