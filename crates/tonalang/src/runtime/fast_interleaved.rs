//! Zero-copy direct interleaved stereo rendering for embedded game-engine and offline workloads.
//!
//! When studio visualization telemetry (`enable_spectrum`, `enable_scope`), metronome click,
//! live hot-reload wire crossfade, and momentary punch-in FX are all inactive, `tonband`'s
//! [`audio_engine::offline_renderer::OfflineRenderContext`] already renders interleaved stereo
//! `[L0, R0, L1, R1, ...]` directly into a caller-supplied buffer. Rendering straight into the
//! caller's slice eliminates intermediate `interleaved_scratch` clears, planar stack buffers,
//! de-interleaving, scope ring copies, and re-interleaving on every 256-frame audio block.

use super::{AudioRuntime, STEREO_CHANNELS, beat_to_metronome_sample_pos};

const DIRECT_BLOCK_FRAMES: usize = 256;

#[inline]
#[must_use]
fn wrap_beat_into_loop_direct(beat: f64, loop_start: f64, loop_len: f64) -> f64 {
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
    /// Returns `true` when interleaved stereo rendering can write directly into the caller's
    /// buffer with zero intermediate planar de-interleave/re-interleave copies.
    #[inline]
    #[must_use]
    pub(crate) const fn can_use_direct_interleaved(&self) -> bool {
        !self.enable_spectrum
            && !self.enable_scope
            && self.wire_crossfade.is_none()
            && !self.metronome.is_enabled()
            && self.momentary_punch_in_fx.is_none()
    }

    fn process_slice_interleaved_direct(&mut self, interleaved_out: &mut [f32]) {
        let frames = interleaved_out.len() / STEREO_CHANNELS;
        if frames == 0 {
            return;
        }

        self.expand_looped_audio_clip_events_if_needed();
        let mut offset = 0_usize;
        while offset < frames {
            self.commit_pending_quantized_events_if_due(false);
            self.evaluate_automation_curves();
            let rate_ratio = self.audio_pll.rate_ratio();
            self.context.state.transport.playback_speed = rate_ratio as f32;
            let effective_bpm = self.bpm.max(20.0) * rate_ratio;
            if (effective_bpm - self.metronome.bpm()).abs() > 1e-6 {
                self.metronome.set_bpm(effective_bpm);
                self.metronome_sample_pos = beat_to_metronome_sample_pos(
                    self.current_beat,
                    self.sample_rate,
                    effective_bpm,
                );
            }
            let beats_per_sec = effective_bpm / 60.0;
            let pass_frames = self.next_control_pass_frames(frames - offset, beats_per_sec);
            let pass_end_beat =
                self.current_beat + self.frames_to_beats(pass_frames, beats_per_sec);

            self.dispatch_events(pass_end_beat, beats_per_sec, pass_frames);
            self.evaluate_active_glides(pass_frames, beats_per_sec);
            self.sync_engine_transport();

            if !self.modulation_bindings.is_empty() {
                self.evaluate_block_modulation_matrix();
            }

            let sample_start = offset * STEREO_CHANNELS;
            let sample_end = (offset + pass_frames) * STEREO_CHANNELS;
            let dst = &mut interleaved_out[sample_start..sample_end];
            if self.embedded_context {
                self.context.process_block_direct(dst);
            } else {
                Self::process_slice_retaining_mixer_track_buffers(
                    &mut self.context,
                    dst,
                    &mut self.retained_mixer_buffers,
                );
            }

            if self.is_running {
                self.metronome_sample_pos =
                    self.metronome_sample_pos.saturating_add(pass_frames as u64);
            }
            self.current_beat = pass_end_beat;
            self.commit_pending_quantized_events_if_due(false);
            self.rendered_frames = self.rendered_frames.saturating_add(pass_frames as u64);
            self.sync_engine_transport();
            self.engine_pass_count += 1;
            offset += pass_frames;
        }
    }

    /// Renders `interleaved_out.len() / 2` stereo frames directly into `interleaved_out` in
    /// 256-frame blocks (non-looping, bit-exact with [`Self::process`] when
    /// [`Self::can_use_direct_interleaved`] holds).
    pub(crate) fn process_interleaved_direct(&mut self, interleaved_out: &mut [f32]) {
        let total_frames = interleaved_out.len() / STEREO_CHANNELS;
        if total_frames == 0 {
            return;
        }
        let aligned = total_frames * STEREO_CHANNELS;
        if !self.is_running {
            interleaved_out[..aligned].fill(0.0);
            return;
        }

        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        let start_beat = self.current_beat;
        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        let start_instant = self.enable_render_timing.then(std::time::Instant::now);

        let mut offset = 0_usize;
        while offset < total_frames {
            let frames = DIRECT_BLOCK_FRAMES.min(total_frames - offset);
            let s0 = offset * STEREO_CHANNELS;
            let s1 = (offset + frames) * STEREO_CHANNELS;
            self.process_slice_interleaved_direct(&mut interleaved_out[s0..s1]);
            offset += frames;
        }

        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        if let Some(t0) = start_instant {
            let beats_rendered = (self.current_beat - start_beat).abs();
            if beats_rendered > 1e-6 {
                if self.render_cost_warm {
                    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                    self.record_beat_render_cost_ms(elapsed_ms, beats_rendered);
                }
                self.render_cost_warm = true;
            }
        }
    }

    /// Direct zero-copy interleaved equivalent of [`Self::process_live_looping`].
    pub(crate) fn process_live_looping_interleaved(
        &mut self,
        interleaved_out: &mut [f32],
        loop_override: Option<(f64, f64)>,
    ) {
        let total_frames = interleaved_out.len() / STEREO_CHANNELS;
        if total_frames == 0 {
            return;
        }
        let aligned = total_frames * STEREO_CHANNELS;
        if !self.is_running {
            interleaved_out[..aligned].fill(0.0);
            return;
        }
        let Some((loop_start, loop_end)) = self.effective_live_loop_bounds(loop_override) else {
            self.process_interleaved_direct(&mut interleaved_out[..aligned]);
            return;
        };
        let loop_len = (loop_end - loop_start).max(0.25);

        if self.current_beat < loop_start || self.current_beat >= loop_end - 1e-9 {
            if self.current_beat >= loop_end - 1e-9 {
                self.flush_loop_boundary_note_offs(loop_end);
                self.commit_pending_quantized_events_if_due(true);
            }
            self.current_beat = wrap_beat_into_loop_direct(self.current_beat, loop_start, loop_len);
            self.next_event_idx = self
                .sorted_events
                .partition_point(|ev| ev.time_in_beats < self.current_beat - 1e-6);
            self.sync_voice_state_for_loop_wrap(self.current_beat);
            self.metronome_sample_pos = beat_to_metronome_sample_pos(
                self.current_beat,
                self.sample_rate,
                self.bpm.max(20.0) * self.audio_pll.rate_ratio(),
            );
            self.sync_engine_transport();
        }

        let mut offset = 0_usize;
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
                    let s0 = offset * STEREO_CHANNELS;
                    let s1 = (offset + pre_wrap_frames) * STEREO_CHANNELS;
                    self.process_interleaved_direct(&mut interleaved_out[s0..s1]);
                    offset += pre_wrap_frames;
                }
                self.flush_loop_boundary_note_offs(loop_end);
                self.commit_pending_quantized_events_if_due(true);
                self.current_beat = loop_start;
                self.next_event_idx = self
                    .sorted_events
                    .partition_point(|ev| ev.time_in_beats < loop_start - 1e-6);
                self.sync_voice_state_for_loop_wrap(loop_start);
                self.metronome_sample_pos = beat_to_metronome_sample_pos(
                    loop_start,
                    self.sample_rate,
                    self.bpm.max(20.0) * rate_ratio,
                );
                self.sync_engine_transport();
                if pre_wrap_frames == 0 && offset < total_frames {
                    let step = remaining.min(DIRECT_BLOCK_FRAMES);
                    let s0 = offset * STEREO_CHANNELS;
                    let s1 = (offset + step) * STEREO_CHANNELS;
                    self.process_interleaved_direct(&mut interleaved_out[s0..s1]);
                    offset += step;
                }
            } else {
                let s0 = offset * STEREO_CHANNELS;
                let s1 = (offset + remaining) * STEREO_CHANNELS;
                self.process_interleaved_direct(&mut interleaved_out[s0..s1]);
                offset += remaining;
            }
        }
    }
}
