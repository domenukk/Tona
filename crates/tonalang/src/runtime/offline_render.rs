//! Offline (faster-than-realtime) master and single-pass multi-stem rendering.
//!
//! [`AudioRuntime::render_offline_streaming`] and [`AudioRuntime::render_mixer_stems_single_pass`]
//! render in fixed-size chunks and hand every chunk to a caller-provided sink, so arbitrarily long
//! master and multi-stem exports execute in a single graph pass and constant O(1) RAM.

use alloc::{vec, vec::Vec};

use audio_engine::{
    engine::AudioThreadState,
    graph::{DataType, NodeId},
    offline_renderer::{
        OfflineRenderContext,
        stems::{MultiTapStemSpec, StemPassCallbacks, StemTapSpec},
    },
};

use super::{AudioRuntime, subsystems_and_video::MasterTempoMap};
use crate::stem_export::MixerChannelStem;
#[cfg(all(feature = "std", feature = "native-codecs"))]
pub use crate::stem_export::export_mixer_stems_single_pass;

/// Frames rendered per `process` call during offline rendering.
pub const OFFLINE_PROCESS_BLOCK_FRAMES: usize = 256;

/// Default frames per chunk handed to an offline streaming sink (~1.5 s at 44.1 kHz).
pub const DEFAULT_OFFLINE_CHUNK_FRAMES: usize = 65_536;

/// Bounded per-stem planar chunk size used by [`AudioRuntime::render_mixer_stems_single_pass`]
/// (`32 KiB` stereo per channel — constant O(1) RAM independent of song length).
pub const DEFAULT_STEM_CHUNK_FRAMES: usize = 4_096;

/// Fallible planar stereo chunk callback used to stream master output alongside single-pass stems.
pub type StereoChunkCallback<'a, E> = dyn FnMut(&[f32], &[f32]) -> Result<(), E> + 'a;

/// Maximum per-channel sample count buffered by in-memory [`AudioRuntime::render_offline`]
/// (`64M` frames ≈ 24 minutes at 44.1 kHz); longer renders should use [`AudioRuntime::render_offline_streaming`].
pub const MAX_IN_MEMORY_OFFLINE_FRAMES: usize = 64 * 1024 * 1024;

const MAX_OFFLINE_CHUNK_FRAMES: usize = 1024 * 1024;
const STEREO_CHANNELS: usize = 2;
const PRIMARY_AUDIO_PORT: usize = 0;
const MIN_EFFECTIVE_BPM: f64 = 20.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const METRONOME_BPM_EPSILON: f64 = 1.0e-6;
const WINDOW_BOUNDARY_HOLD_EPSILON_BEATS: f64 = 1.0e-6;
const MIN_SAFE_SAMPLE_RATE_HZ: f32 = 1.0;
const MIX_EXT_STAGE_SUFFIX: &str = "_mix_ext";

#[must_use]
pub(crate) fn checked_offline_frame_count(duration_secs: f32, sample_rate: f32) -> u64 {
    if !duration_secs.is_finite()
        || duration_secs <= 0.0
        || !sample_rate.is_finite()
        || sample_rate <= 0.0
    {
        return 0;
    }
    let scaled = f64::from(duration_secs) * f64::from(sample_rate);
    let rounded = scaled.round();
    if !rounded.is_finite() || rounded <= 0.0 {
        0
    } else if rounded >= (u64::MAX as f64) {
        u64::MAX
    } else {
        rounded as u64
    }
}

/// Bounded O(1)-RAM planar stereo accumulator that flushes fixed-size chunks to a streaming sink.
struct PlanarStemChunkBuffer {
    left: Vec<f32>,
    right: Vec<f32>,
    capacity_frames: usize,
}

impl PlanarStemChunkBuffer {
    fn new(capacity_frames: usize) -> Self {
        let cap = capacity_frames.max(OFFLINE_PROCESS_BLOCK_FRAMES);
        Self {
            left: Vec::with_capacity(cap),
            right: Vec::with_capacity(cap),
            capacity_frames: cap,
        }
    }

    fn push_interleaved<E>(
        &mut self,
        interleaved: &[f32],
        mut flush: impl FnMut(&[f32], &[f32]) -> Result<(), E>,
    ) -> Result<(), E> {
        let frames = interleaved.as_chunks::<STEREO_CHANNELS>().0;
        let mut cursor = 0_usize;
        while cursor < frames.len() {
            let space = self.capacity_frames - self.left.len();
            let take = (frames.len() - cursor).min(space);
            for &[l, r] in &frames[cursor..cursor + take] {
                self.left.push(l);
                self.right.push(r);
            }
            cursor += take;
            if self.left.len() == self.capacity_frames {
                flush(&self.left, &self.right)?;
                self.left.clear();
                self.right.clear();
            }
        }
        Ok(())
    }

    fn push_silence<E>(
        &mut self,
        frame_count: usize,
        mut flush: impl FnMut(&[f32], &[f32]) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut remaining = frame_count;
        while remaining > 0 {
            let space = self.capacity_frames - self.left.len();
            let take = remaining.min(space);
            self.left.resize(self.left.len() + take, 0.0);
            self.right.resize(self.right.len() + take, 0.0);
            remaining -= take;
            if self.left.len() == self.capacity_frames {
                flush(&self.left, &self.right)?;
                self.left.clear();
                self.right.clear();
            }
        }
        Ok(())
    }

    fn flush_remaining<E>(
        &mut self,
        mut flush: impl FnMut(&[f32], &[f32]) -> Result<(), E>,
    ) -> Result<(), E> {
        if !self.left.is_empty() {
            flush(&self.left, &self.right)?;
            self.left.clear();
            self.right.clear();
        }
        Ok(())
    }
}

impl AudioRuntime {
    /// Renders `duration_secs` of audio offline, delivering consecutive stereo chunks to `sink`.
    /// Memory use is bounded by the chunk size regardless of the render length.
    ///
    /// `chunk_frames` is rounded up to a whole number of [`OFFLINE_PROCESS_BLOCK_FRAMES`], so the
    /// engine always runs the same block sequence and the output is bit-identical for every
    /// chunk size.
    ///
    /// Realtime-only engine features (budget auto-bypass, safety checks, spectrum telemetry) are
    /// disabled for the duration of the render and restored afterwards, also when `sink` fails.
    ///
    /// # Errors
    ///
    /// Returns the first error produced by `sink`; rendering stops at that chunk.
    pub fn render_offline_streaming<E>(
        &mut self,
        duration_secs: f32,
        chunk_frames: usize,
        mut sink: impl FnMut(&[f32], &[f32]) -> Result<(), E>,
    ) -> Result<u64, E> {
        let total_frames = checked_offline_frame_count(duration_secs, self.sample_rate);
        let chunk_frames = aligned_chunk_frames(chunk_frames.min(MAX_OFFLINE_CHUNK_FRAMES));
        let mut left = vec![0.0_f32; chunk_frames];
        let mut right = vec![0.0_f32; chunk_frames];

        let prev_realtime = self.context.state.realtime_safety_checks;
        let prev_auto_bypass = self.context.state.auto_bypass_active;
        let prev_enable_spectrum = self.enable_spectrum;
        self.context.state.realtime_safety_checks = false;
        self.context.state.auto_bypass_active = false;
        self.enable_spectrum = false;
        self.play();

        let mut rendered: u64 = 0;
        let mut result = Ok(());
        while rendered < total_frames {
            let frames = (total_frames - rendered).min(chunk_frames as u64) as usize;
            self.render_offline_chunk(&mut left[..frames], &mut right[..frames]);
            if let Err(err) = sink(&left[..frames], &right[..frames]) {
                result = Err(err);
                break;
            }
            rendered += frames as u64;
        }

        self.pause();
        self.context.state.realtime_safety_checks = prev_realtime;
        self.context.state.auto_bypass_active = prev_auto_bypass;
        self.enable_spectrum = prev_enable_spectrum;
        result.map(|()| rendered)
    }

    /// Renders `duration_secs` of audio offline into memory and returns the left/right channels.
    ///
    /// Guards against non-finite/negative durations and integer/allocation capacity overflow by
    /// clamping to [`MAX_IN_MEMORY_OFFLINE_FRAMES`] and checking `Vec::try_reserve`.
    pub fn render_offline(&mut self, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
        let total_frames = checked_offline_frame_count(duration_secs, self.sample_rate);
        if total_frames == 0 {
            return (Vec::new(), Vec::new());
        }
        let max_frames_u64 = MAX_IN_MEMORY_OFFLINE_FRAMES as u64;
        let bounded_frames = usize::try_from(total_frames.min(max_frames_u64))
            .unwrap_or(MAX_IN_MEMORY_OFFLINE_FRAMES);
        let effective_duration = if total_frames > (bounded_frames as u64) {
            audio_engine::logging::warn!(
                "Clamping in-memory offline render from {total_frames} to {bounded_frames} frames"
            );
            ((bounded_frames as f64) / f64::from(self.sample_rate)) as f32
        } else {
            duration_secs
        };
        let mut left = Vec::new();
        let mut right = Vec::new();
        let prealloc = bounded_frames.min(DEFAULT_OFFLINE_CHUNK_FRAMES);
        if let Err(err) = left
            .try_reserve_exact(prealloc)
            .and_then(|()| right.try_reserve_exact(prealloc))
        {
            audio_engine::logging::warn!(
                "Offline render failed to reserve initial {prealloc} frames: {err}"
            );
            return (Vec::new(), Vec::new());
        }
        let collected = self.render_offline_streaming(
            effective_duration,
            DEFAULT_OFFLINE_CHUNK_FRAMES,
            |chunk_l, chunk_r| {
                let remaining = bounded_frames.saturating_sub(left.len());
                let take_len = chunk_l.len().min(chunk_r.len()).min(remaining);
                if take_len == 0 {
                    return Err(());
                }
                if let Err(err) = left
                    .try_reserve(take_len)
                    .and_then(|()| right.try_reserve(take_len))
                {
                    audio_engine::logging::warn!(
                        "Offline render stopping early on chunk reserve failure: {err}"
                    );
                    return Err(());
                }
                left.extend_from_slice(&chunk_l[..take_len]);
                right.extend_from_slice(&chunk_r[..take_len]);
                if left.len() >= bounded_frames {
                    return Err(());
                }
                Ok(())
            },
        );
        match collected {
            Ok(_) | Err(()) => (left, right),
        }
    }

    /// Renders offline audio for a specific target node or the master mix.
    pub fn render_offline_target(
        &mut self,
        duration_secs: f32,
        target_name: Option<&str>,
    ) -> (Vec<f32>, Vec<f32>) {
        let target_node_id = target_name.and_then(|name| {
            let clean = name.trim_start_matches('#').trim_start_matches(':');
            if clean.eq_ignore_ascii_case("master") || clean.eq_ignore_ascii_case("out") {
                None
            } else {
                crate::evaluator::bounce::resolve_track_chain_tail_node(self, clean)
            }
        });

        let old_mode = self.context.render_mode;
        if let Some(node_id) = target_node_id {
            self.context.render_mode =
                audio_engine::offline_renderer::OfflineRenderMode::BounceInPlace(node_id);
        }

        let (left, right) = self.render_offline(duration_secs);

        self.context.render_mode = old_mode;
        (left, right)
    }

    /// Renders all `channels` (and optionally the simultaneous master mix) in a **single full-graph
    /// pass** and constant O(1) chunk RAM (`ML.106b`).
    ///
    /// Advances the exact note-event scheduler, sample-accurate step-lock/automation control
    /// slicer, active MPE glides, and [`MasterTempoMap`] BPM curves per block while preserving live
    /// cross-track sidechain compression, sub-buses, return sends, and per-track `mix {}` gain/pan.
    ///
    /// When `beat_window` is `Some((start_beat, end_beat, warm_tail_beats))`, performs exact warm
    /// pre-roll to `start_beat` (including variable-tempo curves) and renders `[start_beat, end_beat]`.
    ///
    /// # Errors
    ///
    /// Returns the first error raised by `emit_channel_chunk` or `emit_master_chunk`, restoring
    /// transport and engine safety state before returning.
    pub fn render_mixer_stems_single_pass<E>(
        &mut self,
        channels: &[MixerChannelStem],
        duration_secs: f32,
        beat_window: Option<(f64, f64, f64)>,
        mut emit_channel_chunk: impl FnMut(usize, &[f32], &[f32]) -> Result<(), E>,
        mut emit_master_chunk: Option<&mut StereoChunkCallback<'_, E>>,
    ) -> Result<u64, E> {
        let effective_secs = if let Some((start_beat, end_beat, warm_tail_beats)) = beat_window {
            self.prepare_offline_beat_window(start_beat, end_beat, warm_tail_beats)
        } else {
            duration_secs
        };
        let total_frames = checked_offline_frame_count(effective_secs, self.sample_rate);
        if total_frames == 0 {
            return Ok(0);
        }
        if channels.is_empty() {
            return if let Some(master_sink) = emit_master_chunk {
                self.render_offline_streaming(effective_secs, DEFAULT_STEM_CHUNK_FRAMES, |l, r| {
                    master_sink(l, r)
                })
            } else {
                Ok(0)
            };
        }

        let (specs, spec_to_channel, unmapped_channels) = self.build_mixer_stem_tap_specs(channels);
        if specs.is_empty() {
            let mut silent_l = Vec::new();
            let mut silent_r = Vec::new();
            return self.render_offline_streaming(
                effective_secs,
                DEFAULT_STEM_CHUNK_FRAMES,
                |master_l, master_r| {
                    let n = master_l.len().min(master_r.len());
                    silent_l.resize(n, 0.0);
                    silent_r.resize(n, 0.0);
                    for &ch_idx in &unmapped_channels {
                        emit_channel_chunk(ch_idx, &silent_l[..n], &silent_r[..n])?;
                    }
                    if let Some(master_sink) = emit_master_chunk.as_deref_mut() {
                        master_sink(&master_l[..n], &master_r[..n])?;
                    }
                    Ok(())
                },
            );
        }

        let prev_realtime = self.context.state.realtime_safety_checks;
        let prev_auto_bypass = self.context.state.auto_bypass_active;
        let prev_enable_spectrum = self.enable_spectrum;
        self.context.state.realtime_safety_checks = false;
        self.context.state.auto_bypass_active = false;
        self.enable_spectrum = false;
        self.play();
        self.expand_looped_audio_clip_events_if_needed();

        let channel_bufs: Vec<PlanarStemChunkBuffer> = (0..channels.len())
            .map(|_| PlanarStemChunkBuffer::new(DEFAULT_STEM_CHUNK_FRAMES))
            .collect();
        let mut master_buf = emit_master_chunk
            .is_some()
            .then(|| PlanarStemChunkBuffer::new(DEFAULT_STEM_CHUNK_FRAMES));
        let mut master_click_l = Vec::new();
        let mut master_click_r = Vec::new();

        let staging_sr = f64::from(self.sample_rate.max(MIN_SAFE_SAMPLE_RATE_HZ));
        let mut render_ctx = core::mem::replace(
            &mut self.context,
            OfflineRenderContext::new(staging_sr, STEREO_CHANNELS),
        );

        let mut outer_block_remaining = 0_usize;
        let pending_pass_end_beat = core::cell::Cell::new(self.current_beat);
        let runtime_cell = core::cell::RefCell::new(self);
        let channel_sink_cell = core::cell::RefCell::new((channel_bufs, &mut emit_channel_chunk));

        let pass_outcome = render_ctx.render_multi_tap_stems_single_pass_driven(
            &specs,
            total_frames,
            OFFLINE_PROCESS_BLOCK_FRAMES,
            None,
            StemPassCallbacks {
                prepare_block: |state: &mut AudioThreadState, _offset: u64, max_frames: usize| {
                    if outer_block_remaining == 0 {
                        outer_block_remaining = max_frames;
                    }
                    let window_cap = outer_block_remaining.min(max_frames);
                    let mut rt = runtime_cell.borrow_mut();
                    core::mem::swap(&mut rt.context.state, state);
                    let (pass_frames, pass_end_beat) = rt.prepare_stem_scheduler_pass(window_cap);
                    core::mem::swap(&mut rt.context.state, state);
                    outer_block_remaining = window_cap.saturating_sub(pass_frames);
                    pending_pass_end_beat.set(pass_end_beat);
                    pass_frames
                },
                after_block: |state: &mut AudioThreadState,
                              _block_origin: u64,
                              master_interleaved: &[f32]| {
                    let pass_frames = master_interleaved.len() / STEREO_CHANNELS;
                    let mut rt = runtime_cell.borrow_mut();
                    core::mem::swap(&mut rt.context.state, state);
                    rt.finish_stem_scheduler_pass(pass_frames, pending_pass_end_beat.get());
                    core::mem::swap(&mut rt.context.state, state);

                    {
                        let mut sink_guard = channel_sink_cell.borrow_mut();
                        let (ref mut bufs, ref mut emit_ch) = *sink_guard;
                        for &unmapped_idx in &unmapped_channels {
                            bufs[unmapped_idx]
                                .push_silence(pass_frames, |l, r| emit_ch(unmapped_idx, l, r))?;
                        }
                    }

                    if let (Some(m_buf), Some(m_sink)) =
                        (master_buf.as_mut(), emit_master_chunk.as_deref_mut())
                    {
                        rt.push_master_block_into_buffer(
                            master_interleaved,
                            m_buf,
                            &mut master_click_l,
                            &mut master_click_r,
                            m_sink,
                        )?;
                    } else if rt.is_running {
                        rt.metronome_sample_pos =
                            rt.metronome_sample_pos.saturating_add(pass_frames as u64);
                    }
                    Ok(())
                },
            },
            |spec_idx, interleaved| {
                let ch_idx = spec_to_channel[spec_idx];
                let mut sink_guard = channel_sink_cell.borrow_mut();
                let (ref mut bufs, ref mut emit_ch) = *sink_guard;
                bufs[ch_idx].push_interleaved(interleaved, |l, r| emit_ch(ch_idx, l, r))
            },
        );

        let rt = runtime_cell.into_inner();
        let (mut channel_bufs, emit_channel_chunk) = channel_sink_cell.into_inner();
        rt.context = render_ctx;
        rt.pause();
        rt.context.state.realtime_safety_checks = prev_realtime;
        rt.context.state.auto_bypass_active = prev_auto_bypass;
        rt.enable_spectrum = prev_enable_spectrum;

        let _stem_results = pass_outcome?;

        for (ch_idx, buf) in channel_bufs.iter_mut().enumerate() {
            buf.flush_remaining(|l, r| emit_channel_chunk(ch_idx, l, r))?;
        }
        if let (Some(mut m_buf), Some(m_sink)) = (master_buf, emit_master_chunk) {
            m_buf.flush_remaining(|l, r| m_sink(l, r))?;
        }

        Ok(total_frames)
    }

    fn build_mixer_stem_tap_specs(
        &self,
        channels: &[MixerChannelStem],
    ) -> (Vec<MultiTapStemSpec>, Vec<usize>, Vec<usize>) {
        let mut specs = Vec::with_capacity(channels.len());
        let mut spec_to_channel = Vec::with_capacity(channels.len());
        let mut unmapped = Vec::new();

        for (ch_idx, channel) in channels.iter().enumerate() {
            let mut taps: Vec<(NodeId, usize)> = Vec::with_capacity(channel.tail_node_ids.len());
            for tail_name in &channel.tail_node_ids {
                if let Some(tap) = self.resolve_mixer_tail_tap(tail_name)
                    && !taps.contains(&tap)
                {
                    taps.push(tap);
                }
            }
            if let Some(&(first_node, first_port)) = taps.first() {
                let primary = StemTapSpec {
                    stem_id: channel.channel_id.clone(),
                    tap_node_id: first_node,
                    output_port: first_port,
                    apply_fader: true,
                    pre_fader_node_id: None,
                    target_sample_rate: None,
                    limiter_ceiling: None,
                };
                specs.push(MultiTapStemSpec::with_additional_taps(
                    primary,
                    taps[1..].to_vec(),
                ));
                spec_to_channel.push(ch_idx);
            } else {
                unmapped.push(ch_idx);
            }
        }
        (specs, spec_to_channel, unmapped)
    }

    fn resolve_mixer_tail_tap(&self, tail_name: &str) -> Option<(NodeId, usize)> {
        let mix_ext_override = self.current_graph.as_ref().and_then(|graph| {
            graph
                .connections
                .iter()
                .find(|c| {
                    c.source_id == tail_name
                        && !c.is_modulation
                        && c.target_param.is_none()
                        && c.target_id.ends_with(MIX_EXT_STAGE_SUFFIX)
                })
                .map(|c| c.target_id.as_str())
        });
        let node_id = mix_ext_override
            .and_then(|ext| self.name_to_node_id.get(ext).copied())
            .or_else(|| self.name_to_node_id.get(tail_name).copied())?;
        let port_idx = self
            .context
            .state
            .node_id_to_dense
            .get(&node_id)
            .and_then(|&dense| self.context.state.node_definitions.get(dense))
            .and_then(Option::as_ref)
            .and_then(|def| {
                def.outputs
                    .iter()
                    .position(|p| p.data_types.is_empty() || p.data_types[0] == DataType::Audio)
            })
            .unwrap_or(PRIMARY_AUDIO_PORT);
        Some((node_id, port_idx))
    }

    fn prepare_stem_scheduler_pass(&mut self, window_cap: usize) -> (usize, f64) {
        self.commit_pending_quantized_events_if_due(false);
        self.evaluate_automation_curves();
        let rate_ratio = self.audio_pll.rate_ratio();
        self.context.state.transport.playback_speed = rate_ratio as f32;
        let effective_bpm = self.bpm.max(MIN_EFFECTIVE_BPM) * rate_ratio;
        if (effective_bpm - self.metronome.bpm()).abs() > METRONOME_BPM_EPSILON {
            self.metronome.set_bpm(effective_bpm);
            self.metronome_sample_pos = super::beat_to_metronome_sample_pos(
                self.current_beat,
                self.sample_rate,
                effective_bpm,
            );
        }
        let beats_per_sec = effective_bpm / SECONDS_PER_MINUTE;
        let pass_frames = self.next_control_pass_frames(window_cap, beats_per_sec);
        let pass_end_beat = self.current_beat + self.frames_to_beats(pass_frames, beats_per_sec);

        self.dispatch_events(pass_end_beat, beats_per_sec, pass_frames);
        self.evaluate_active_glides(pass_frames, beats_per_sec);
        self.sync_engine_transport();
        if !self.modulation_bindings.is_empty() {
            self.evaluate_block_modulation_matrix();
        }
        let cmd_rx = self.context.command_sender().receiver();
        self.context.state.process_incoming_commands(&cmd_rx);
        (pass_frames, pass_end_beat)
    }

    fn finish_stem_scheduler_pass(&mut self, pass_frames: usize, pass_end_beat: f64) {
        self.current_beat = pass_end_beat;
        self.commit_pending_quantized_events_if_due(false);
        self.rendered_frames = self.rendered_frames.saturating_add(pass_frames as u64);
        self.sync_engine_transport();
        self.engine_pass_count = self.engine_pass_count.saturating_add(1);
    }

    fn push_master_block_into_buffer<E>(
        &mut self,
        master_interleaved: &[f32],
        master_buf: &mut PlanarStemChunkBuffer,
        scratch_l: &mut Vec<f32>,
        scratch_r: &mut Vec<f32>,
        sink: &mut StereoChunkCallback<'_, E>,
    ) -> Result<(), E> {
        let pairs = master_interleaved.as_chunks::<STEREO_CHANNELS>().0;
        let frames = pairs.len();
        let needs_post =
            self.wire_crossfade.is_some() || (self.is_running && self.metronome.is_enabled());
        if !needs_post {
            if self.is_running {
                self.metronome_sample_pos = self.metronome_sample_pos.saturating_add(frames as u64);
            }
            return master_buf.push_interleaved(master_interleaved, |l, r| sink(l, r));
        }

        scratch_l.clear();
        scratch_r.clear();
        scratch_l.reserve(frames);
        scratch_r.reserve(frames);
        for &[l, r] in pairs {
            scratch_l.push(l);
            scratch_r.push(r);
        }
        if let Some(ref mut xfade) = self.wire_crossfade
            && xfade.apply_crossfade_slice(scratch_l, scratch_r)
        {
            self.wire_crossfade = None;
        }
        if self.is_running {
            if self.metronome.is_enabled() {
                self.metronome
                    .mix_into_stereo(self.metronome_sample_pos, scratch_l, scratch_r);
            }
            self.metronome_sample_pos = self.metronome_sample_pos.saturating_add(frames as u64);
        }
        for i in 0..frames {
            master_buf.push_interleaved(&[scratch_l[i], scratch_r[i]], |l, r| sink(l, r))?;
        }
        Ok(())
    }

    /// Warm-seeks to `start` across a variable-tempo [`MasterTempoMap`] curve before rendering a
    /// chapter or stem window.
    pub(super) fn seek_to_beat_warm_variable_tempo(
        &mut self,
        start: f64,
        warm_tail: f64,
        tempo_map: &MasterTempoMap,
    ) {
        let warm_origin = (start - warm_tail).max(0.0);
        let sr = f64::from(self.sample_rate);
        #[cfg(feature = "super-nodes")]
        let warm_start_frame = libm::round(tempo_map.seconds_at_beat(warm_origin) * sr) as usize;
        let preroll_frames =
            libm::round(tempo_map.duration_secs_between(warm_origin, start) * sr) as usize;

        self.seek_to_beat_warm(warm_origin, 0.0);
        self.bpm = tempo_map.bpm_at_beat(warm_origin);
        self.sync_engine_transport();

        let (prev_running, prev_spectrum, prev_scope, prev_rt, prev_bypass) = (
            self.is_running,
            self.enable_spectrum,
            self.enable_scope,
            self.context.state.realtime_safety_checks,
            self.context.state.auto_bypass_active,
        );
        self.is_running = true;
        self.enable_spectrum = false;
        self.enable_scope = false;
        self.context.state.realtime_safety_checks = false;
        self.context.state.auto_bypass_active = false;

        #[cfg(feature = "super-nodes")]
        if warm_start_frame > 0 {
            for node in self.context.state.nodes.iter_mut().flatten() {
                if let Some(mb) = node
                    .as_any_mut()
                    .downcast_mut::<audio_engine::modules::master_bus::MasterBusNode>()
                {
                    mb.advance_skipped_frames(warm_start_frame);
                }
            }
        }

        // Hold back events at `>= start - 1e-6` so block discretization near `start` can never
        // prematurely consume window-start note or automation events during pre-roll.
        let boundary_idx = self
            .sorted_events
            .partition_point(|ev| ev.time_in_beats < start - WINDOW_BOUNDARY_HOLD_EPSILON_BEATS);
        let tail_events = self.sorted_events.split_off(boundary_idx);
        self.invalidate_sorted_events_cache();

        let mut scratch = [0.0_f32; OFFLINE_PROCESS_BLOCK_FRAMES * STEREO_CHANNELS];
        let mut remaining = preroll_frames;
        while remaining > 0 {
            let chunk = remaining.min(OFFLINE_PROCESS_BLOCK_FRAMES);
            self.render_preroll_chunk(chunk, &mut scratch);
            remaining -= chunk;
        }

        self.sorted_events.extend(tail_events);
        self.invalidate_sorted_events_cache();
        self.current_beat = start;
        self.next_event_idx = boundary_idx;
        self.bpm = tempo_map.bpm_at_beat(start);
        self.evaluate_automation_curves();
        let cmd_rx = self.context.command_sender().receiver();
        self.context.state.process_incoming_commands(&cmd_rx);

        for node in self.context.state.nodes.iter_mut().flatten() {
            if let Some(warp_node) = node
                .as_any_mut()
                .downcast_mut::<audio_engine::modules::warp::WarpNode>()
            {
                warp_node.seek_and_prime((start - warp_node.start_beat).max(0.0));
            }
        }

        self.is_running = prev_running;
        self.enable_spectrum = prev_spectrum;
        self.enable_scope = prev_scope;
        self.context.state.realtime_safety_checks = prev_rt;
        self.context.state.auto_bypass_active = prev_bypass;
        self.metronome_sample_pos = super::beat_to_metronome_sample_pos(
            start,
            self.sample_rate,
            self.bpm.max(MIN_EFFECTIVE_BPM) * self.audio_pll.rate_ratio(),
        );
        self.metronome.seek_sample(self.metronome_sample_pos);
    }

    /// Fills one streaming chunk using [`OFFLINE_PROCESS_BLOCK_FRAMES`]-sized `process` calls.
    fn render_offline_chunk(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (block_l, block_r) in left
            .chunks_mut(OFFLINE_PROCESS_BLOCK_FRAMES)
            .zip(right.chunks_mut(OFFLINE_PROCESS_BLOCK_FRAMES))
        {
            self.process(block_l, block_r);
        }
    }
}

/// Rounds a requested chunk size up to a whole, non-zero number of process blocks.
const fn aligned_chunk_frames(requested: usize) -> usize {
    let blocks = requested.div_ceil(OFFLINE_PROCESS_BLOCK_FRAMES);
    if blocks == 0 {
        OFFLINE_PROCESS_BLOCK_FRAMES
    } else {
        blocks * OFFLINE_PROCESS_BLOCK_FRAMES
    }
}

#[cfg(test)]
mod tests {
    use core::convert::Infallible;

    use super::*;

    const TEST_SAMPLE_RATE: f32 = 48_000.0;
    const TEST_DURATION_SECS: f32 = 0.5;
    const SMALL_CHUNK_FRAMES: usize = 1_000;

    fn runtime_with_tone() -> AudioRuntime {
        let script = r"
bpm: 120
automix: off
tone = PolySynth(waveform: #saw, cutoff: 3000hz, gain: 0.3)
tone > out
tone [C3 E3 G3 C4]/8
";
        let compiled = crate::compile(script);
        let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
        runtime.load_graph(compiled.graph.expect("compiled graph"), false);
        runtime
    }

    #[test]
    fn streaming_render_matches_in_memory_render_sample_for_sample() {
        let (memory_l, memory_r) = runtime_with_tone().render_offline(TEST_DURATION_SECS);

        let mut streamed_l = Vec::new();
        let mut streamed_r = Vec::new();
        let mut max_chunk = 0usize;
        let frames = runtime_with_tone()
            .render_offline_streaming(TEST_DURATION_SECS, SMALL_CHUNK_FRAMES, |l, r| {
                max_chunk = max_chunk.max(l.len());
                streamed_l.extend_from_slice(l);
                streamed_r.extend_from_slice(r);
                Ok::<(), Infallible>(())
            })
            .unwrap_or_else(|never| match never {});

        assert_eq!(frames as usize, memory_l.len());
        assert_eq!(
            max_chunk,
            aligned_chunk_frames(SMALL_CHUNK_FRAMES),
            "chunks must be rounded up to whole process blocks"
        );
        assert_eq!(max_chunk % OFFLINE_PROCESS_BLOCK_FRAMES, 0);
        assert!(
            memory_l.iter().any(|s| s.abs() > 1e-3),
            "test tone must be audible"
        );
        assert_channels_identical("left", &streamed_l, &memory_l);
        assert_channels_identical("right", &streamed_r, &memory_r);
    }

    /// Asserts bit-identical channels, reporting the first divergent frame and the peak error.
    fn assert_channels_identical(channel: &str, streamed: &[f32], memory: &[f32]) {
        assert_eq!(
            streamed.len(),
            memory.len(),
            "{channel} channel length differs"
        );
        let first_mismatch = streamed
            .iter()
            .zip(memory)
            .position(|(a, b)| a.to_bits() != b.to_bits());
        let max_error = streamed
            .iter()
            .zip(memory)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            first_mismatch.is_none(),
            "{channel} channel depends on chunking: first divergent frame {first_mismatch:?}, \
             peak error {max_error}"
        );
    }

    #[test]
    fn streaming_render_stops_at_first_sink_error_and_restores_realtime_state() {
        let mut runtime = runtime_with_tone();
        let mut chunks_seen = 0usize;
        let outcome =
            runtime.render_offline_streaming(TEST_DURATION_SECS, SMALL_CHUNK_FRAMES, |_, _| {
                chunks_seen += 1;
                if chunks_seen == 2 {
                    Err("disk full")
                } else {
                    Ok(())
                }
            });
        assert_eq!(outcome, Err("disk full"));
        assert_eq!(chunks_seen, 2, "rendering must stop at the failing chunk");
        assert!(
            runtime.enable_spectrum,
            "spectrum telemetry must be restored after an error"
        );
        assert!(
            !runtime.is_running,
            "transport must be paused after an error"
        );
    }

    #[test]
    fn checked_offline_frame_count_rounds_exact_block_durations_without_truncating() {
        const BLOCK_FRAMES: usize = 64;
        const CD_SAMPLE_RATE: f32 = 44_100.0;
        let block_secs = (BLOCK_FRAMES as f32) / CD_SAMPLE_RATE;
        assert_eq!(
            checked_offline_frame_count(block_secs, CD_SAMPLE_RATE),
            BLOCK_FRAMES as u64,
            "64 / 44100.0 * 44100.0 (~63.999999) must round to 64 frames, not truncate to 63"
        );
        assert_eq!(checked_offline_frame_count(0.0, CD_SAMPLE_RATE), 0);
        assert_eq!(checked_offline_frame_count(-1.0, CD_SAMPLE_RATE), 0);
        assert_eq!(checked_offline_frame_count(f32::NAN, CD_SAMPLE_RATE), 0);
        assert_eq!(
            checked_offline_frame_count(f32::INFINITY, CD_SAMPLE_RATE),
            0
        );
        assert_eq!(
            checked_offline_frame_count(f32::MAX, CD_SAMPLE_RATE),
            u64::MAX
        );
    }
}
