//! Zero-allocation planar block rendering, seek crossfading, loop wrapping, punch-in FX,
//! and in-place note-off advancement for [`crate::WasmAudioRuntime`].

use std::{borrow::Cow, sync::Arc};

use audio_engine::{
    commands::AudioCommand,
    data_model::MidiEvent,
    events::TimedMidiEvent,
    graph::{GraphMessage, LoopMode, NodeId},
    metronome::SampleTransportClock,
    modules::sequencer::engine::SequencerEngine,
};
use tonalang::{
    compile,
    evaluator::audio_tracks::{WarpMode, parse_pitch_semitones},
    runtime::RuntimeTelemetryFrame,
};

use crate::{
    WasmAudioRuntime,
    constants::{
        LOOP_REGION_EPSILON_BEATS, MAX_LINEAR_FADER_GAIN, MAX_STOP_DECLICK_SAMPLES,
        MIDI_CC_ALL_NOTES_OFF, MIDI_CHANNEL_COUNT, MIN_BPM, MIN_STOP_DECLICK_SAMPLES,
        PENDING_NOTE_OFFS_CAPACITY, STOP_DECLICK_DURATION_SECS, STOP_DECLICK_SAMPLES,
    },
};

const DEFAULT_WORKLET_PATCH: &str = tonalang::DEFAULT_INITIAL_SCRIPT;
const SECONDS_PER_MINUTE_F64: f64 = 60.0;
const DEFAULT_STOP_QUANTUM_FRAMES: usize = 128;
const SR_48KHZ: f32 = 48_000.0;
const SR_MATCH_EPS: f32 = 0.5;
pub const MAX_HOT_SWAP_XFADE_FRAMES: usize = 512;
const MAX_HOT_SWAP_LOOKAHEAD_FLUSH_FRAMES: usize = 1024;
/// Linear threshold (`-1.0 dBFS`) below which live `WebAudio` DAC safety protection is bit-exact.
const DAC_SAFETY_KNEE_THRESHOLD_LINEAR: f32 = 0.891_250_9;
/// Asymptotic output ceiling (`-0.1 dBFS`) preventing post-`MasterBus` overlays from clipping DACs.
const DAC_SAFETY_CEILING_LINEAR: f32 = 0.988_553_1;

/// Applies a $C^1$-smooth, bit-exact-below-threshold DAC ceiling so live overlays
/// (`mix_active_slice_voices`, `browser_preview`, `master_punch_in_fx`, `stop_declick`)
/// never clip past `0 dBFS` or emit non-finite samples.
#[inline]
fn apply_dac_safety_ceiling(left: &mut [f32], right: &mut [f32]) {
    let headroom = DAC_SAFETY_CEILING_LINEAR - DAC_SAFETY_KNEE_THRESHOLD_LINEAR;
    let sanitize = |sample: f32| -> f32 {
        if !sample.is_finite() {
            return 0.0;
        }
        let mag = sample.abs();
        if mag <= DAC_SAFETY_KNEE_THRESHOLD_LINEAR {
            return sample;
        }
        let excess = mag - DAC_SAFETY_KNEE_THRESHOLD_LINEAR;
        let shaped = DAC_SAFETY_KNEE_THRESHOLD_LINEAR + headroom * (excess / (excess + headroom));
        shaped.copysign(sample)
    };
    for s in left.iter_mut() {
        *s = sanitize(*s);
    }
    for s in right.iter_mut() {
        *s = sanitize(*s);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopDeclickPhase {
    Idle,
    Armed,
    PlayingOut,
}

#[derive(Debug)]
pub struct StopDeclickState {
    pub phase: StopDeclickPhase,
    pub pos: usize,
    pub total: usize,
    pub buf_l: Vec<f32>,
    pub buf_r: Vec<f32>,
}

impl StopDeclickState {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let total = if (sample_rate - SR_48KHZ).abs() < SR_MATCH_EPS {
            STOP_DECLICK_SAMPLES
        } else {
            ((sample_rate * STOP_DECLICK_DURATION_SECS).round() as usize)
                .clamp(MIN_STOP_DECLICK_SAMPLES, MAX_STOP_DECLICK_SAMPLES)
        };
        let cap = total
            .max(MAX_STOP_DECLICK_SAMPLES)
            .max(DEFAULT_STOP_QUANTUM_FRAMES);
        Self {
            phase: StopDeclickPhase::Idle,
            pos: total,
            total,
            buf_l: vec![0.0_f32; cap],
            buf_r: vec![0.0_f32; cap],
        }
    }

    #[inline]
    pub const fn arm(&mut self) {
        self.phase = StopDeclickPhase::Armed;
        self.pos = 0;
    }

    #[inline]
    pub const fn cancel(&mut self) {
        self.phase = StopDeclickPhase::Idle;
        self.pos = self.total;
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PendingNoteOff {
    pub target_node_id: NodeId,
    pub note: u8,
    pub remaining_frames: usize,
}

/// Pre-resolved clip / sustained note descriptor rebuilt off the RT thread for zero-allocation
/// mid-clip live seeking inside [`WasmAudioRuntime::seek_live_in_place`].
#[derive(Debug, Clone)]
pub struct PrecomputedSpanClip {
    pub node_id: NodeId,
    pub is_sampler: bool,
    pub start_beat: f64,
    pub end_beat: f64,
    pub base_offset_beats: f64,
    pub playback_rate: f64,
    pub pitch_semitones: f32,
    pub time_stretch: f32,
    pub warp_speed: f32,
    pub is_reversed: bool,
    pub is_looped: bool,
    pub midi_note: u8,
    pub velocity: f32,
    pub sample_duration_secs: f64,
    pub sample_ref: Option<Arc<str>>,
    pub sample_data: Option<Arc<Vec<f32>>>,
    pub sample_rate: f32,
    pub sample_channels: usize,
    pub needs_sample_swap: bool,
}

impl WasmAudioRuntime {
    /// Returns a borrowed slice over the first `frames.min(4096)` left planar samples.
    #[must_use]
    pub fn planar_left_slice(&self, frames: usize) -> &[f32] {
        let count = frames.min(self.planar_left_buf.len());
        &self.planar_left_buf[..count]
    }

    /// Returns a borrowed slice over the first `frames.min(4096)` right planar samples.
    #[must_use]
    pub fn planar_right_slice(&self, frames: usize) -> &[f32] {
        let count = frames.min(self.planar_right_buf.len());
        &self.planar_right_buf[..count]
    }

    pub(crate) fn flush_armed_stop_declick_before_audition(&mut self) {
        if !self.runtime.is_running && self.stop_declick.phase == StopDeclickPhase::Armed {
            self.materialize_stop_declick_tail_in_place();
        }
    }

    pub(crate) fn silence_all_nodes_in_place(&mut self) {
        for slot in &self.lookup.nodes {
            if slot.is_sampler {
                self.runtime
                    .context
                    .state
                    .handle_command(AudioCommand::SendNodeMessage(
                        slot.node_id,
                        GraphMessage::HardStop,
                    ));
            }
            for ch in 0..MIDI_CHANNEL_COUNT {
                self.runtime.context.state.inject_midi_event_in_place(
                    slot.node_id,
                    TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::ControlChange {
                            channel: ch,
                            controller: MIDI_CC_ALL_NOTES_OFF,
                            value: 0.0,
                        },
                    },
                );
            }
        }
        self.runtime.mpe_allocator.reset();
        self.runtime.active_glides.clear();
        self.browser_preview.silence_all();
    }

    pub(crate) fn capture_hot_swap_outgoing_tail_in_place(&mut self) {
        let xfade_n = self
            .seek_xfade_total
            .min(MAX_HOT_SWAP_XFADE_FRAMES)
            .min(self.seek_xfade_l.len())
            .min(self.seek_xfade_r.len());
        if xfade_n == 0 || self.runtime.current_graph.is_none() {
            return;
        }
        let mut tail_l = [0.0_f32; MAX_HOT_SWAP_XFADE_FRAMES];
        let mut tail_r = [0.0_f32; MAX_HOT_SWAP_XFADE_FRAMES];
        let saved_beat = self.runtime.current_beat;
        let saved_idx = self.runtime.next_event_idx;
        let saved_spec = self.runtime.enable_spectrum;
        let saved_running = self.runtime.is_running;
        let effective_bpm = self.runtime.bpm.max(MIN_BPM) * self.runtime.audio_pll.rate_ratio();
        let spb = SampleTransportClock::samples_per_quarter_beat(self.sample_rate, effective_bpm);
        let saved_metro_sample = (saved_beat.max(0.0) * spb + 0.5).floor() as u64;

        self.runtime.next_event_idx = self.runtime.sorted_events.len();
        self.runtime.enable_spectrum = false;
        self.runtime.is_running = true;
        self.runtime
            .process(&mut tail_l[..xfade_n], &mut tail_r[..xfade_n]);
        self.runtime.is_running = saved_running;
        self.runtime.enable_spectrum = saved_spec;
        self.runtime.current_beat = saved_beat;
        self.runtime.next_event_idx = saved_idx;
        self.runtime.metronome.seek_sample(saved_metro_sample);

        if self.seek_xfade_pos < self.seek_xfade_total {
            self.apply_seek_crossfade(&mut tail_l[..xfade_n], &mut tail_r[..xfade_n]);
        }
        self.seek_xfade_l[..xfade_n].copy_from_slice(&tail_l[..xfade_n]);
        self.seek_xfade_r[..xfade_n].copy_from_slice(&tail_r[..xfade_n]);
        self.seek_xfade_total = xfade_n;
        self.seek_xfade_pos = 0;
    }

    /// Drains stale pre-swap samples from a persisted master bus's look-ahead delay rings so the
    /// hot-swap input discontinuity does not exit the limiter/maximizer after `seek_xfade` finishes.
    pub(crate) fn flush_hot_swap_master_lookahead_in_place(&mut self) {
        let Some(master_dense) = self.runtime.context.state.master_output_node else {
            return;
        };
        let latency_frames = self
            .runtime
            .context
            .state
            .nodes
            .get(master_dense)
            .and_then(Option::as_deref)
            .map_or(0, |node| {
                node.as_any()
                    .downcast_ref::<audio_engine::modules::master_bus::MasterBusNode>()
                    .map_or_else(
                        || node.latency_samples() as usize,
                        |mb| {
                            mb.limiter_node.latency_samples_impl() as usize
                                + mb.maximizer_node.latency_samples() as usize
                        },
                    )
            })
            .min(MAX_HOT_SWAP_LOOKAHEAD_FLUSH_FRAMES);
        if latency_frames == 0 || self.runtime.current_graph.is_none() {
            return;
        }
        let mut discard_l = [0.0_f32; MAX_HOT_SWAP_LOOKAHEAD_FLUSH_FRAMES];
        let mut discard_r = [0.0_f32; MAX_HOT_SWAP_LOOKAHEAD_FLUSH_FRAMES];
        let saved_beat = self.runtime.current_beat;
        let saved_idx = self.runtime.next_event_idx;
        let saved_spec = self.runtime.enable_spectrum;
        let saved_running = self.runtime.is_running;
        let effective_bpm = self.runtime.bpm.max(MIN_BPM) * self.runtime.audio_pll.rate_ratio();
        let spb = SampleTransportClock::samples_per_quarter_beat(self.sample_rate, effective_bpm);
        let saved_metro_sample = (saved_beat.max(0.0) * spb + 0.5).floor() as u64;

        self.runtime.next_event_idx = self.runtime.sorted_events.len();
        self.runtime.enable_spectrum = false;
        self.runtime.is_running = true;
        self.runtime.process(
            &mut discard_l[..latency_frames],
            &mut discard_r[..latency_frames],
        );
        self.runtime.is_running = saved_running;
        self.runtime.enable_spectrum = saved_spec;
        self.runtime.current_beat = saved_beat;
        self.runtime.next_event_idx = saved_idx;
        self.runtime.metronome.seek_sample(saved_metro_sample);
    }

    fn materialize_stop_declick_tail_in_place(&mut self) {
        let n = self.stop_declick.total;
        if n == 0 {
            self.stop_declick.cancel();
            return;
        }
        let mut buf_l = core::mem::take(&mut self.stop_declick.buf_l);
        let mut buf_r = core::mem::take(&mut self.stop_declick.buf_r);
        let quantum = n
            .max(DEFAULT_STOP_QUANTUM_FRAMES)
            .min(buf_l.len())
            .min(buf_r.len());
        buf_l[..quantum].fill(0.0);
        buf_r[..quantum].fill(0.0);

        let frozen_beat = self.runtime.current_beat;
        if self.runtime.current_graph.is_some() {
            let saved_idx = self.runtime.next_event_idx;
            let saved_spec = self.runtime.enable_spectrum;
            let saved_metro = self.runtime.is_metronome_enabled();
            self.runtime.next_event_idx = self.runtime.sorted_events.len();
            self.runtime.enable_spectrum = false;
            self.runtime.set_metronome_enabled(false);
            self.runtime.is_running = true;
            self.runtime
                .process(&mut buf_l[..quantum], &mut buf_r[..quantum]);
            self.runtime.is_running = false;
            self.runtime.set_metronome_enabled(saved_metro);
            self.runtime.enable_spectrum = saved_spec;
            self.runtime.current_beat = frozen_beat;
            self.runtime.next_event_idx = saved_idx;
        }
        let fade_len = n.min(quantum);
        self.mix_active_slice_voices(&mut buf_l[..fade_len], &mut buf_r[..fade_len]);
        self.browser_preview
            .mix_stereo_block(&mut buf_l[..fade_len], &mut buf_r[..fade_len]);
        self.master_punch_in_fx.process_stereo(
            &mut buf_l[..fade_len],
            &mut buf_r[..fade_len],
            self.runtime.bpm,
            frozen_beat,
        );

        let inv_n = core::f32::consts::PI / (fade_len.max(1) as f32);
        for i in 0..fade_len {
            let w = f32::midpoint(1.0, audio_engine::fast_math::fast_cos((i as f32) * inv_n));
            buf_l[i] *= w;
            buf_r[i] *= w;
        }
        self.stop_declick.buf_l = buf_l;
        self.stop_declick.buf_r = buf_r;
        self.stop_declick.total = fade_len;
        self.stop_declick.pos = 0;
        self.stop_declick.phase = StopDeclickPhase::PlayingOut;

        self.silence_all_nodes_in_place();
        self.pending_note_offs.clear();
        self.active_slice_voices.clear();
    }

    fn apply_stop_declick_tail(&mut self, left_out: &mut [f32], right_out: &mut [f32]) {
        if self.runtime.is_running || self.stop_declick.phase != StopDeclickPhase::PlayingOut {
            return;
        }
        let frames = left_out.len().min(right_out.len());
        let rem = self
            .stop_declick
            .total
            .saturating_sub(self.stop_declick.pos);
        let copy_n = frames.min(rem);
        let base = self.stop_declick.pos;
        for i in 0..copy_n {
            left_out[i] = (left_out[i] + self.stop_declick.buf_l[base + i])
                .clamp(-MAX_LINEAR_FADER_GAIN, MAX_LINEAR_FADER_GAIN);
            right_out[i] = (right_out[i] + self.stop_declick.buf_r[base + i])
                .clamp(-MAX_LINEAR_FADER_GAIN, MAX_LINEAR_FADER_GAIN);
        }
        self.stop_declick.pos += copy_n;
        if self.stop_declick.pos >= self.stop_declick.total {
            self.stop_declick.cancel();
        }
    }

    pub(crate) fn render_planar_into(
        &mut self,
        left_out: &mut [f32],
        right_out: &mut [f32],
    ) -> usize {
        let frames = left_out.len().min(right_out.len());
        if frames == 0 {
            return 0;
        }
        if !self.runtime.is_running && self.stop_declick.phase == StopDeclickPhase::Armed {
            self.materialize_stop_declick_tail_in_place();
        }
        self.advance_pending_note_offs(frames);
        let block_start_beat = self.runtime.current_beat;
        if self.runtime.current_graph.is_none() {
            left_out[..frames].fill(0.0);
            right_out[..frames].fill(0.0);
            self.audition_frames_remaining = self.audition_frames_remaining.saturating_sub(frames);
        } else if self.runtime.is_running {
            let loop_override = (self.loop_enabled && self.loop_length_beats > 0.0).then_some((
                self.loop_start_beat,
                self.loop_start_beat + self.loop_length_beats,
            ));
            self.section_morph.advance_track_handoffs(
                &mut self.session_launcher,
                &mut self.runtime,
                frames,
            );
            self.session_launcher.process_block(
                &mut self.runtime,
                &mut left_out[..frames],
                &mut right_out[..frames],
                loop_override,
            );
            self.section_morph
                .apply_transition_dsp(&mut left_out[..frames], &mut right_out[..frames]);
            self.apply_seek_crossfade(&mut left_out[..frames], &mut right_out[..frames]);
        } else if self.audition_frames_remaining > 0 {
            let saved_beat = self.runtime.current_beat;
            let saved_idx = self.runtime.next_event_idx;
            self.runtime.next_event_idx = self.runtime.sorted_events.len();
            self.runtime.is_running = true;
            self.runtime
                .process(&mut left_out[..frames], &mut right_out[..frames]);
            self.runtime.is_running = false;
            self.runtime.current_beat = saved_beat;
            self.runtime.next_event_idx = saved_idx;
            self.audition_frames_remaining = self.audition_frames_remaining.saturating_sub(frames);
        } else {
            left_out[..frames].fill(0.0);
            right_out[..frames].fill(0.0);
        }
        self.mix_active_slice_voices(&mut left_out[..frames], &mut right_out[..frames]);
        self.browser_preview
            .mix_stereo_block(&mut left_out[..frames], &mut right_out[..frames]);
        self.master_punch_in_fx.process_stereo(
            &mut left_out[..frames],
            &mut right_out[..frames],
            self.runtime.bpm,
            block_start_beat,
        );
        self.apply_stop_declick_tail(&mut left_out[..frames], &mut right_out[..frames]);
        self.mix_calibration_test_tone(&mut left_out[..frames], &mut right_out[..frames]);
        apply_dac_safety_ceiling(&mut left_out[..frames], &mut right_out[..frames]);
        self.last_left.clear();
        self.last_left.extend_from_slice(&left_out[..frames]);
        self.last_right.clear();
        self.last_right.extend_from_slice(&right_out[..frames]);
        frames
    }

    pub(crate) fn apply_seek_crossfade(&mut self, left_out: &mut [f32], right_out: &mut [f32]) {
        if self.seek_xfade_pos >= self.seek_xfade_total || self.seek_xfade_total == 0 {
            return;
        }
        let frames = left_out.len().min(right_out.len());
        let total_f = self.seek_xfade_total as f32;
        let mut i = 0;
        while self.seek_xfade_pos < self.seek_xfade_total && i < frames {
            let angle = ((self.seek_xfade_pos as f32) / total_f) * core::f32::consts::PI;
            let w_old = f32::midpoint(1.0, audio_engine::fast_math::fast_cos(angle));
            let w_new = 1.0 - w_old;
            left_out[i] = w_old * self.seek_xfade_l[self.seek_xfade_pos] + w_new * left_out[i];
            right_out[i] = w_old * self.seek_xfade_r[self.seek_xfade_pos] + w_new * right_out[i];
            self.seek_xfade_pos += 1;
            i += 1;
        }
    }

    /// Returns `true` when the synthesized metronome click track is enabled.
    #[must_use]
    pub const fn is_metronome_enabled(&self) -> bool {
        self.runtime.is_metronome_enabled()
    }

    /// Captures the typed [`RuntimeTelemetryFrame`] from the most recently rendered stereo block.
    #[must_use]
    pub fn capture_telemetry_frame(&self) -> RuntimeTelemetryFrame {
        let mut frame = self
            .runtime
            .capture_telemetry_frame(&self.last_left, &self.last_right);
        frame.current_beat = self.current_beat();
        frame
    }

    pub(crate) fn wrap_playhead_to_loop_region(&mut self) {
        if self.runtime.current_beat < 0.0 {
            self.runtime.current_beat = 0.0;
            self.runtime.next_event_idx = 0;
        }
        if !self.loop_enabled {
            return;
        }
        let (start, len) = if self.loop_length_beats > 0.0 {
            (self.loop_start_beat, self.loop_length_beats)
        } else {
            let graph_len = self
                .runtime
                .current_graph
                .as_ref()
                .map_or(0.0, |g| g.loop_length_beats);
            (0.0, graph_len)
        };
        if len > 0.0 {
            let end = start + len;
            if self.runtime.current_beat >= end {
                self.runtime.commit_pending_quantized_events_if_due(true);
                let wrapped = start + (self.runtime.current_beat - start).rem_euclid(len);
                self.runtime.current_beat = wrapped;
                self.runtime.next_event_idx = self
                    .runtime
                    .sorted_events
                    .partition_point(|ev| ev.time_in_beats < wrapped - LOOP_REGION_EPSILON_BEATS);
            }
        }
    }

    pub(crate) fn ensure_default_graph(&mut self) {
        if self.runtime.current_graph.is_none() {
            let was_running = self.runtime.is_running;
            let compiled = compile(DEFAULT_WORKLET_PATCH);
            if let Some(graph) = compiled.graph {
                self.runtime.load_graph(graph, false);
                if was_running {
                    self.runtime.play();
                }
                self.rebuild_precomputed_lookup(DEFAULT_WORKLET_PATCH);
                self.rebuild_spanning_clip_table();
                self.session_launcher.rebuild_from_runtime(&self.runtime);
            }
        }
    }

    /// Rebuilds the pre-resolved spanning clip table off the real-time thread whenever a script
    /// loads or a sample is registered, enabling strictly zero-allocation live mid-clip seeking.
    pub(crate) fn rebuild_spanning_clip_table(&mut self) {
        const UNITY_RATE_EPS: f64 = 1.0e-4;
        self.spanning_clips.clear();

        // Count how many distinct sample references each sampler node uses so single-sample tracks
        // skip `LoadSample` entirely during live seek.
        let mut distinct_per_node: Vec<(NodeId, Vec<&str>)> = Vec::new();
        for slot in &self.lookup.nodes {
            if slot.is_sampler && !slot.sample_path.is_empty() {
                distinct_per_node.push((slot.node_id, vec![slot.sample_path.as_str()]));
            }
        }
        let active_events = self
            .runtime
            .pending_quantized_events
            .as_ref()
            .map_or(&self.runtime.sorted_events, |(_, evs, _)| evs);
        for ev in active_events {
            if ev.event_type != "note_on" {
                continue;
            }
            let Some(raw_slot) = self.lookup.nodes.iter().find(|n| n.name == ev.target_id) else {
                continue;
            };
            let slot = if !raw_slot.is_generator
                && let Some(gi) = raw_slot.generator_fallback_idx
            {
                &self.lookup.nodes[gi]
            } else {
                raw_slot
            };
            if !slot.is_sampler {
                continue;
            }
            if let Some(s) = ev.params.get("sample").and_then(serde_json::Value::as_str) {
                if let Some((_, list)) = distinct_per_node
                    .iter_mut()
                    .find(|(nid, _)| *nid == slot.node_id)
                {
                    if !list.contains(&s) {
                        list.push(s);
                    }
                } else {
                    distinct_per_node.push((slot.node_id, vec![s]));
                }
            }
        }

        for ev in active_events {
            if ev.event_type != "note_on" {
                continue;
            }
            let Some(raw_slot) = self.lookup.nodes.iter().find(|n| n.name == ev.target_id) else {
                continue;
            };
            let slot = if !raw_slot.is_generator
                && let Some(gi) = raw_slot.generator_fallback_idx
            {
                &self.lookup.nodes[gi]
            } else {
                raw_slot
            };
            let dur = ev
                .params
                .get("duration_beats")
                .or_else(|| ev.params.get("duration"))
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.5);
            if dur <= 1.0e-6 {
                continue;
            }
            if !slot.is_sampler && (slot.is_drum || dur < 0.125) {
                continue;
            }
            if slot.is_sampler && ev.params.contains_key("slice_index") {
                continue;
            }

            let base_offset_beats = ev
                .params
                .get("offset")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            let warp_mode = ev
                .params
                .get("warp")
                .and_then(serde_json::Value::as_str)
                .map_or(WarpMode::Off, WarpMode::parse);
            let playback_rate = ev
                .params
                .get("playback_rate")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(1.0);
            let pitch_semitones = ev
                .params
                .get("pitch")
                .and_then(|v| {
                    v.as_f64()
                        .or_else(|| v.as_str().and_then(parse_pitch_semitones))
                })
                .unwrap_or(0.0) as f32;
            let is_stretched = warp_mode != WarpMode::Off
                && ((playback_rate - 1.0).abs() > UNITY_RATE_EPS
                    || f64::from(pitch_semitones).abs() > UNITY_RATE_EPS);
            let time_stretch = if is_stretched {
                warp_mode.sampler_time_stretch_param()
            } else {
                0.0
            };
            let warp_speed = if is_stretched {
                (playback_rate as f32).clamp(0.1, 4.0)
            } else {
                1.0
            };
            let is_reversed = ev.params.get("reverse").is_some_and(|v| {
                v.as_bool() == Some(true)
                    || v.as_f64().is_some_and(|f| f.abs() > 0.5)
                    || v.as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case("true") || s.trim() == "1")
            });
            let is_looped = ev
                .params
                .get("loop")
                .and_then(serde_json::Value::as_f64)
                .is_some_and(|l| l > 0.0);
            let midi_note = ev
                .params
                .get("note")
                .and_then(|v| {
                    v.as_f64()
                        .map(|n| n.round().clamp(0.0, 127.0) as u8)
                        .or_else(|| v.as_str().map(crate::parse_note_name_to_midi))
                })
                .unwrap_or(60);
            let velocity = ev
                .params
                .get("velocity")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(1.0)
                .clamp(0.01, 1.0) as f32;

            let mut sample_duration_secs = 0.0_f64;
            let mut sample_ref_arc = None;
            let mut sample_data = None;
            let mut sample_rate = self.sample_rate;
            let mut sample_channels = 1usize;
            if slot.is_sampler {
                let sample_ref = ev
                    .params
                    .get("sample")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(slot.sample_path.as_str());
                if let Some(entry) = self.runtime.lookup_pre_resolved_sample(sample_ref) {
                    sample_channels = entry.channels;
                    sample_rate = entry.sample_rate;
                    sample_duration_secs = entry.duration_secs;
                    sample_ref_arc = Some(Arc::clone(&entry.sample_ref));
                    sample_data = Some(Arc::clone(&entry.data));
                }
            }
            let needs_sample_swap = distinct_per_node
                .iter()
                .find(|(nid, _)| *nid == slot.node_id)
                .is_some_and(|(_, list)| list.len() > 1);

            self.spanning_clips.push(PrecomputedSpanClip {
                node_id: slot.node_id,
                is_sampler: slot.is_sampler,
                start_beat: ev.time_in_beats,
                end_beat: ev.time_in_beats + dur,
                base_offset_beats,
                playback_rate,
                pitch_semitones,
                time_stretch,
                warp_speed,
                is_reversed,
                is_looped,
                midi_note,
                velocity,
                sample_duration_secs,
                sample_ref: sample_ref_arc,
                sample_data,
                sample_rate,
                sample_channels,
                needs_sample_swap,
            });
        }
    }

    pub(crate) fn enqueue_pending_note_off(&mut self, entry: PendingNoteOff) {
        if self.pending_note_offs.len() >= PENDING_NOTE_OFFS_CAPACITY {
            let evicted = self.pending_note_offs.swap_remove(0);
            self.runtime.context.state.inject_midi_event_in_place(
                evicted.target_node_id,
                TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel: 0,
                        note: evicted.note,
                        velocity: 0.0,
                    },
                },
            );
        }
        self.pending_note_offs.push(entry);
    }

    pub(crate) fn advance_pending_note_offs(&mut self, block_frames: usize) {
        if self.pending_note_offs.is_empty() {
            return;
        }
        let mut idx = 0;
        while idx < self.pending_note_offs.len() {
            if self.pending_note_offs[idx].remaining_frames <= block_frames {
                let expired = self.pending_note_offs.swap_remove(idx);
                let timing = expired.remaining_frames.min(block_frames.saturating_sub(1)) as u32;
                self.runtime.context.state.inject_midi_event_in_place(
                    expired.target_node_id,
                    TimedMidiEvent {
                        timing,
                        event: MidiEvent::NoteOff {
                            channel: 0,
                            note: expired.note,
                            velocity: 0.0,
                        },
                    },
                );
            } else {
                self.pending_note_offs[idx].remaining_frames -= block_frames;
                idx += 1;
            }
        }
    }

    /// Executes a live transport seek to `clamped_target` with zero heap allocations.
    pub(crate) fn seek_live_in_place(&mut self, clamped_target: f64) {
        let _rt_guard = audio_engine::safety::RealTimeGuard::new();
        let loop_len = self
            .runtime
            .current_graph
            .as_ref()
            .map_or(0.0, |g| g.loop_length_beats);
        let resolved_beat = if loop_len > 0.0 && clamped_target >= loop_len {
            clamped_target % loop_len
        } else {
            clamped_target
        };

        self.silence_all_nodes_in_place();
        if self.runtime.pending_quantized_events.is_some() {
            self.runtime.commit_pending_quantized_events_if_due(true);
        }
        self.runtime.current_beat = resolved_beat;
        self.runtime.next_event_idx = self
            .runtime
            .sorted_events
            .partition_point(|ev| ev.time_in_beats < resolved_beat - LOOP_REGION_EPSILON_BEATS);
        let effective_bpm = self.runtime.bpm.max(MIN_BPM) * self.runtime.audio_pll.rate_ratio();
        let spb = SampleTransportClock::samples_per_quarter_beat(self.sample_rate, effective_bpm);
        let sample_pos = (resolved_beat.max(0.0) * spb + 0.5).floor() as u64;
        self.runtime.metronome.seek_sample(sample_pos);

        self.retrigger_spanning_clips_at_beat(resolved_beat, None);
    }

    /// Re-triggers active audio clips and sustained notes spanning `target_beat` (`0` heap allocs).
    /// When `only_missing_from` is `Some(prev_ids)`, only nodes absent from `prev_ids` are triggered.
    /// Returns `true` if at least one spanning clip or note was injected.
    pub(crate) fn retrigger_spanning_clips_at_beat(
        &mut self,
        target_beat: f64,
        only_missing_from: Option<&[NodeId]>,
    ) -> bool {
        let mut retriggered_any = false;
        let loop_len = self
            .runtime
            .current_graph
            .as_ref()
            .map_or(0.0, |g| g.loop_length_beats);
        let resolved_beat = if loop_len > 0.0 && target_beat >= loop_len {
            target_beat % loop_len
        } else {
            target_beat
        };
        if resolved_beat > LOOP_REGION_EPSILON_BEATS {
            const SEMITONES_PER_OCTAVE_F32: f32 = 12.0;
            let bpm_safe = self.runtime.bpm.max(MIN_BPM);
            for clip_idx in 0..self.spanning_clips.len() {
                let node_id = self.spanning_clips[clip_idx].node_id;
                if let Some(prev_ids) = only_missing_from
                    && prev_ids.contains(&node_id)
                {
                    continue;
                }
                let start_beat = self.spanning_clips[clip_idx].start_beat;
                let end_beat = self.spanning_clips[clip_idx].end_beat;
                if !(start_beat < resolved_beat - LOOP_REGION_EPSILON_BEATS
                    && end_beat > resolved_beat + LOOP_REGION_EPSILON_BEATS)
                {
                    continue;
                }
                let midi_note = self.spanning_clips[clip_idx].midi_note;
                let velocity = self.spanning_clips[clip_idx].velocity;
                if self.spanning_clips[clip_idx].is_sampler {
                    let dur_secs = self.spanning_clips[clip_idx].sample_duration_secs;
                    if dur_secs <= 1.0e-6 {
                        continue;
                    }
                    let elapsed_beats = (resolved_beat - start_beat).max(0.0);
                    let total_offset_beats =
                        self.spanning_clips[clip_idx].base_offset_beats + elapsed_beats;
                    let time_stretch = self.spanning_clips[clip_idx].time_stretch;
                    let warp_speed = self.spanning_clips[clip_idx].warp_speed;
                    let pitch_st = self.spanning_clips[clip_idx].pitch_semitones;
                    let playback_rate = self.spanning_clips[clip_idx].playback_rate;
                    let is_stretched = time_stretch >= 0.5;
                    let effective_rate = if is_stretched {
                        playback_rate
                    } else {
                        playback_rate * f64::from(2.0_f32.powf(pitch_st / SEMITONES_PER_OCTAVE_F32))
                    };
                    let offset_secs =
                        total_offset_beats * (SECONDS_PER_MINUTE_F64 / bpm_safe) * effective_rate;
                    let mut norm = offset_secs / dur_secs;
                    let is_looped = self.spanning_clips[clip_idx].is_looped;
                    if norm >= 1.0 - 1.0e-5 {
                        if is_looped {
                            norm %= 1.0;
                        } else {
                            continue;
                        }
                    }
                    if self.spanning_clips[clip_idx].needs_sample_swap
                        && let Some(ref arc) = self.spanning_clips[clip_idx].sample_data
                    {
                        self.runtime
                            .context
                            .state
                            .handle_command(AudioCommand::SendNodeMessage(
                                node_id,
                                GraphMessage::LoadSample {
                                    note: 60,
                                    data: Arc::clone(arc),
                                    sample_rate: Some(self.spanning_clips[clip_idx].sample_rate),
                                    channels: Some(self.spanning_clips[clip_idx].sample_channels),
                                    note_range: Some((0, 127)),
                                    velocity_range: None,
                                    base_bpm: None,
                                    layer: 0,
                                },
                            ));
                        if let Some(ref sample_ref) = self.spanning_clips[clip_idx].sample_ref {
                            self.runtime.record_active_sampler_clip_in_place(
                                node_id,
                                Arc::clone(sample_ref),
                                dur_secs,
                            );
                        }
                    }
                    let is_reversed = self.spanning_clips[clip_idx].is_reversed;
                    let rev_one_shot = if is_reversed && !is_looped { 1.0 } else { 0.0 };
                    let mode = if is_reversed {
                        LoopMode::Reverse
                    } else if is_looped {
                        LoopMode::Forward
                    } else {
                        LoopMode::Off
                    };
                    self.runtime
                        .context
                        .state
                        .handle_command(AudioCommand::UpdateParam(
                            node_id,
                            Cow::Borrowed("reverse_one_shot"),
                            rev_one_shot,
                        ));
                    self.runtime
                        .context
                        .state
                        .handle_command(AudioCommand::SendNodeMessage(
                            node_id,
                            GraphMessage::SetLoopMode(mode),
                        ));
                    self.runtime
                        .context
                        .state
                        .handle_command(AudioCommand::UpdateParam(
                            node_id,
                            Cow::Borrowed("pitch_offset"),
                            pitch_st,
                        ));
                    self.runtime
                        .context
                        .state
                        .handle_command(AudioCommand::UpdateParam(
                            node_id,
                            Cow::Borrowed("time_stretch"),
                            time_stretch,
                        ));
                    self.runtime
                        .context
                        .state
                        .handle_command(AudioCommand::UpdateParam(
                            node_id,
                            Cow::Borrowed("warp_speed"),
                            warp_speed,
                        ));
                    self.runtime.context.state.inject_midi_event_in_place(
                        node_id,
                        TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::ControlChange {
                                channel: 0,
                                controller: SequencerEngine::CC_SAMPLE_START_OFFSET,
                                value: norm.clamp(0.0, 1.0) as f32,
                            },
                        },
                    );
                }
                self.runtime.context.state.inject_midi_event_in_place(
                    node_id,
                    TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOn {
                            channel: 0,
                            note: midi_note,
                            velocity,
                        },
                    },
                );
                retriggered_any = true;
            }
        }
        retriggered_any
    }
}
