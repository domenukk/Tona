use alloc::vec::Vec;

use super::{ProcessPlaybackContext, TriggerCompZoneContext};
use crate::{
    events::{MidiEvent, TimedCvEvent, TimedMidiEvent},
    fast_math::{
        Q32_ONE_I64, Q32_SHIFT, Q64_SHIFT, f32_to_i64_q32_32_soft_free, f64_to_f32_soft_free,
        f64_to_i64_q32_32_soft_free, f64_to_i128_q64_soft_free, i128_q64_to_f64_soft_free,
        ieee754::fast_absf, q64_div_to_q64, q64_mul_to_rounded_i64, u64_to_f64_soft_free,
    },
    graph::DataBatch,
    modules::sequencer::{
        clock::SequencerClock,
        node::{
            DEFAULT_TRANSPORT_SPEED, HALT_SPEED_EPSILON, MAX_TRANSPORT_SPEED, MIN_TRANSPORT_SPEED,
            SequencerNode, new_preallocated_cv_lane, per_track_cv_capacity,
            per_track_event_capacity,
        },
    },
};

/// `~1e-9` samples in Q63.64 (`floor(1e-9 * 2^64)`), matching exact inclusive boundary behavior.
const VIRTUAL_BOUNDARY_EPS_Q64: i128 = 18_446_744_074;
const UNITY_SPEED_TOLERANCE_F32: f32 = 1e-6;
const SECONDS_PER_MINUTE_F32: f32 = 60.0;
const LENGTH_OVERRIDE_PORT_OFFSET: usize = 11;
const CLIP_STOPPED_CV_TOLERANCE: f32 = 0.5;
const STOPPED_PATTERN_OVERRIDE: i32 = -1;
const NO_PATTERN_OVERRIDE_SENTINEL_F32: f32 = -2.0;
const NO_LENGTH_OVERRIDE_SENTINEL_F32: f32 = -1.0;
const MAX_INLINE_TRACK_OVERRIDES: usize = 32;

#[inline]
fn audio_buffer_sample_at_frame(buf: &crate::graph::AudioBuffer, frame_idx: usize) -> Option<f32> {
    let ch = buf.channels().max(1);
    let buf_frames = buf.as_raw().len() / ch;
    if buf_frames == 0 {
        return None;
    }
    if buf.is_silent() {
        return Some(0.0);
    }
    let clamped = frame_idx.min(buf_frames - 1);
    Some(buf.as_raw()[clamped * ch] * buf.gain())
}

#[inline]
fn decode_pattern_override_cv(val: f32) -> Option<i32> {
    if !val.is_finite() {
        None
    } else if val >= 0.0 {
        Some(val as i32)
    } else if val <= crate::modules::clip_launcher::CLIP_STOPPED_CV + CLIP_STOPPED_CV_TOLERANCE {
        Some(STOPPED_PATTERN_OVERRIDE)
    } else {
        None
    }
}

#[inline]
fn decode_length_override_cv(val: f32) -> Option<usize> {
    if val.is_finite() && val >= 0.0 {
        Some(val as usize)
    } else {
        None
    }
}

#[inline]
const fn encode_pattern_override_f32(pat: Option<i32>) -> f32 {
    if let Some(idx) = pat {
        idx as f32
    } else {
        NO_PATTERN_OVERRIDE_SENTINEL_F32
    }
}

#[inline]
fn decode_encoded_pattern_override_f32(encoded: f32) -> Option<i32> {
    (encoded > NO_PATTERN_OVERRIDE_SENTINEL_F32 + 0.25).then_some(encoded as i32)
}

#[inline]
const fn encode_length_override_f32(len: Option<usize>) -> f32 {
    if let Some(v) = len {
        v as f32
    } else {
        NO_LENGTH_OVERRIDE_SENTINEL_F32
    }
}

#[inline]
fn decode_encoded_length_override_f32(encoded: f32) -> Option<usize> {
    (encoded >= 0.0).then_some(encoded as usize)
}

#[inline]
const fn point_frame_index(pt: &crate::data_model::AutomationPoint<f32>) -> usize {
    let f = f64_to_i64_q32_32_soft_free(pt.position_beats) >> Q32_SHIFT;
    if f > 0 { f as usize } else { 0 }
}

fn record_audio_cv_transitions(
    lane: &mut crate::data_model::AutomationLane<f32>,
    buf: &crate::graph::AudioBuffer,
    encode_sample: impl Fn(Option<f32>) -> f32,
) {
    lane.points.clear();
    let ch = buf.channels().max(1);
    let buf_frames = buf.as_raw().len() / ch;
    let mut prev_enc = f32::NAN;
    for f in 0..buf_frames {
        let enc = encode_sample(audio_buffer_sample_at_frame(buf, f));
        if (f == 0 || (enc - prev_enc).abs() > 0.25) && lane.points.len() < lane.points.capacity() {
            lane.points.push(crate::data_model::AutomationPoint {
                position_beats: u64_to_f64_soft_free(f as u64),
                value: enc,
                curve: crate::data_model::CurveType::Hold,
            });
            prev_enc = enc;
        }
    }
}

#[inline]
fn lookup_lane_value_at_frame(
    lane: &crate::data_model::AutomationLane<f32>,
    frame_idx: usize,
) -> Option<f32> {
    let first = lane.points.first()?;
    let mut chosen = first.value;
    for pt in &lane.points[1..] {
        if point_frame_index(pt) <= frame_idx {
            chosen = pt.value;
        } else {
            break;
        }
    }
    Some(chosen)
}

impl SequencerNode {
    pub(crate) fn initialize_process_buffers(
        &mut self,
    ) -> (Vec<Vec<TimedMidiEvent>>, Vec<Vec<TimedCvEvent>>) {
        let mut per_track_events = core::mem::take(&mut self.per_track_events);
        let mut per_track_cv_events = core::mem::take(&mut *self.per_track_cv_events);
        let event_cap = per_track_event_capacity();
        let cv_cap = per_track_cv_capacity();

        while per_track_events.len() < self.track_count {
            per_track_events.push(Vec::with_capacity(event_cap));
        }
        for events in &mut per_track_events {
            events.clear();
        }
        self.engine.deferred_events.retain(|deferred| {
            if deferred.event.timing == 0
                && matches!(deferred.event.event, MidiEvent::NoteOff { .. })
            {
                if deferred.port_index < per_track_events.len() {
                    per_track_events[deferred.port_index].push(deferred.event);
                }
                false
            } else {
                true
            }
        });
        while per_track_cv_events.len() < self.track_count {
            per_track_cv_events.push(Vec::with_capacity(cv_cap));
        }
        for events in &mut per_track_cv_events {
            events.clear();
        }

        if self.current_cv.len() < self.track_count {
            self.current_cv.resize(self.track_count, (0.0, 0.0));
        }

        while self.cv1_lanes.len() < self.track_count {
            self.cv1_lanes.push(new_preallocated_cv_lane());
        }

        while self.cv2_lanes.len() < self.track_count {
            self.cv2_lanes.push(new_preallocated_cv_lane());
        }
        (per_track_events, per_track_cv_events)
    }

    pub(crate) fn resolve_length_overrides(
        &self,
        inputs: &DataBatch,
        length_overrides: &mut Vec<Option<usize>>,
    ) {
        length_overrides.clear();
        length_overrides.resize(self.track_count, None);
        for (i, item) in length_overrides
            .iter_mut()
            .enumerate()
            .take(self.track_count)
        {
            let input_idx = LENGTH_OVERRIDE_PORT_OFFSET + i;
            let val_opt = inputs.get(input_idx).and_then(|v| {
                v.as_audio()
                    .and_then(|buf| audio_buffer_sample_at_frame(buf, 0))
                    .or_else(|| v.as_control())
            });
            if let Some(val) = val_opt {
                *item = decode_length_override_cv(val);
            }
        }
    }

    pub(crate) fn resolve_pattern_overrides(&mut self, inputs: &DataBatch) {
        self.pattern_overrides_scratch.clear();
        self.pattern_overrides_scratch
            .resize(self.track_count, None);
        let pat_base_idx = LENGTH_OVERRIDE_PORT_OFFSET + self.track_count;
        let lane_limit = self
            .track_count
            .min(self.cv1_lanes.len())
            .min(self.cv2_lanes.len());

        for i in 0..self.track_count {
            let pat_port = pat_base_idx + i;
            let val_opt = inputs.get(pat_port).and_then(|v| {
                v.as_audio()
                    .and_then(|buf| audio_buffer_sample_at_frame(buf, 0))
                    .or_else(|| v.as_control())
            });
            let first_pat = val_opt.and_then(decode_pattern_override_cv);
            self.pattern_overrides_scratch[i] = first_pat;

            if i >= lane_limit {
                continue;
            }
            if let Some(buf) = inputs.get(pat_port).and_then(|v| v.as_audio()) {
                record_audio_cv_transitions(&mut self.cv1_lanes[i], buf, |s| {
                    encode_pattern_override_f32(s.and_then(decode_pattern_override_cv))
                });
            } else {
                let pat_points = &mut self.cv1_lanes[i].points;
                pat_points.clear();
                if pat_points.capacity() > 0 {
                    pat_points.push(crate::data_model::AutomationPoint {
                        position_beats: 0.0,
                        value: encode_pattern_override_f32(first_pat),
                        curve: crate::data_model::CurveType::Hold,
                    });
                }
            }

            let len_port = LENGTH_OVERRIDE_PORT_OFFSET + i;
            if let Some(buf) = inputs.get(len_port).and_then(|v| v.as_audio()) {
                record_audio_cv_transitions(&mut self.cv2_lanes[i], buf, |s| {
                    encode_length_override_f32(s.and_then(decode_length_override_cv))
                });
            } else {
                self.cv2_lanes[i].points.clear();
            }
        }
    }

    #[inline]
    fn pattern_override_at_frame(&self, track_idx: usize, frame_idx: usize) -> Option<i32> {
        if let Some(lane) = self.cv1_lanes.get(track_idx)
            && let Some(val) = lookup_lane_value_at_frame(lane, frame_idx)
        {
            return decode_encoded_pattern_override_f32(val);
        }
        self.pattern_overrides_scratch
            .get(track_idx)
            .copied()
            .flatten()
    }

    #[inline]
    fn length_override_at_frame(
        &self,
        track_idx: usize,
        frame_idx: usize,
        fallback: &[Option<usize>],
    ) -> Option<usize> {
        if let Some(lane) = self.cv2_lanes.get(track_idx)
            && let Some(val) = lookup_lane_value_at_frame(lane, frame_idx)
        {
            return decode_encoded_length_override_f32(val);
        }
        fallback.get(track_idx).copied().flatten()
    }

    fn dispatch_step_at_frame(
        &mut self,
        params: crate::modules::sequencer::process::StepTransitionParams,
        base_length_overrides: &[Option<usize>],
        step_len_buf: &mut [Option<usize>; MAX_INLINE_TRACK_OVERRIDES],
        per_track_events: &mut [Vec<TimedMidiEvent>],
        per_track_cv_events: &mut [Vec<TimedCvEvent>],
    ) {
        for track_idx in 0..self.track_count {
            let pat = self.pattern_override_at_frame(track_idx, params.frame_idx);
            if let Some(slot) = self.pattern_overrides_scratch.get_mut(track_idx) {
                *slot = pat;
            }
        }
        for (track_idx, dst) in step_len_buf.iter_mut().enumerate().take(self.track_count) {
            *dst =
                self.length_override_at_frame(track_idx, params.frame_idx, base_length_overrides);
        }
        let eff_len_slice: &[Option<usize>] = if self.track_count <= MAX_INLINE_TRACK_OVERRIDES {
            &step_len_buf[..self.track_count]
        } else {
            base_length_overrides
        };
        self.process_step_transition(params, per_track_events, per_track_cv_events, eff_len_slice);
    }

    fn flush_mid_block_stopped_clip_tracks(
        &mut self,
        frames: usize,
        per_track_events: &mut [Vec<TimedMidiEvent>],
    ) {
        let last_frame = frames.saturating_sub(1);
        let lane_limit = self.track_count.min(self.cv1_lanes.len());
        for track_idx in 0..lane_limit {
            let mut mid_stop_frame: Option<usize> = None;
            let pts = &self.cv1_lanes[track_idx].points;
            for idx in 1..pts.len() {
                let cur_pat = decode_encoded_pattern_override_f32(pts[idx].value);
                let prev_pat = decode_encoded_pattern_override_f32(pts[idx - 1].value);
                if cur_pat == Some(STOPPED_PATTERN_OVERRIDE)
                    && prev_pat != Some(STOPPED_PATTERN_OVERRIDE)
                {
                    mid_stop_frame = Some(point_frame_index(&pts[idx]).min(last_frame));
                }
            }
            let end_pat = self.pattern_override_at_frame(track_idx, last_frame);
            if let Some(slot) = self.pattern_overrides_scratch.get_mut(track_idx) {
                *slot = end_pat;
            }
            if let Some(stop_frame) = mid_stop_frame
                && end_pat == Some(STOPPED_PATTERN_OVERRIDE)
            {
                let has_active = self
                    .engine
                    .active_notes
                    .iter()
                    .any(|n| n.port_index == track_idx)
                    || self
                        .engine
                        .deferred_events
                        .iter()
                        .any(|d| d.port_index == track_idx)
                    || self
                        .engine
                        .deferred_cv_events
                        .iter()
                        .any(|d| d.port_index == track_idx);
                if has_active {
                    self.engine.flush_active_notes_for_track(
                        track_idx,
                        stop_frame as u32,
                        per_track_events,
                    );
                }
                if track_idx < self.last_pattern_overrides.len() {
                    self.last_pattern_overrides[track_idx] = Some(STOPPED_PATTERN_OVERRIDE);
                }
                if track_idx < self.per_track_last_abs_step.len() {
                    self.per_track_last_abs_step[track_idx] = None;
                }
            }
        }
    }

    #[inline(never)]
    pub(crate) fn process_active_playback(&mut self, ctx: ProcessPlaybackContext) {
        let start_abs_sample = ctx.start_abs_sample;
        let end_abs_sample = ctx.end_abs_sample;
        let frames = ctx.frames;
        let samples_per_beat_q64 = ctx.samples_per_beat_q64;
        let samples_per_step_base_q64 = ctx.samples_per_step_base_q64;
        let length_overrides = ctx.length_overrides;
        let per_track_events = ctx.per_track_events;
        let per_track_cv_events = ctx.per_track_cv_events;
        let context = ctx.context;

        self.ensure_per_track_step_buffers();
        let mut step_len_buf = [None; MAX_INLINE_TRACK_OVERRIDES];
        for track_idx in 0..self.track_count {
            let pat = self.pattern_override_at_frame(track_idx, 0);
            if let Some(slot) = self.pattern_overrides_scratch.get_mut(track_idx) {
                *slot = pat;
            }
        }
        self.flush_stopped_clip_tracks(per_track_events);

        // Distinguish genuine backward seek / loop wrap from live tempo or sample-rate
        // rescales (where `position_samples` shifts while beat position moves smoothly forward).
        if let Some(last_sample) = self.clock.last_processed_sample {
            let old_sps_q64 = self.clock.last_samples_per_step_q64;
            let rate_changed = old_sps_q64 > 0 && old_sps_q64 != samples_per_step_base_q64;
            if rate_changed {
                let old_q32 = (old_sps_q64 >> Q32_SHIFT).max(1);
                let new_q32 = (samples_per_step_base_q64 >> Q32_SHIFT).max(1);
                let prev_end_excl = last_sample.saturating_add(1);
                let expected_start =
                    (i128::from(prev_end_excl).saturating_mul(new_q32) / old_q32) as i64;
                let step_len_samples = (samples_per_step_base_q64 >> Q64_SHIFT).max(1) as i64;
                let tol = (step_len_samples / 4).max(32);
                if start_abs_sample.saturating_add(tol) < expected_start {
                    self.clock.reset();
                    self.per_track_last_abs_step.fill(None);
                    self.engine.deferred_events.clear();
                    self.engine.deferred_cv_events.clear();
                } else if start_abs_sample > expected_start.saturating_add(tol) {
                    self.clock.last_processed_step = None;
                    self.per_track_last_abs_step.fill(None);
                    self.clock.last_processed_sample = Some(start_abs_sample.saturating_sub(1));
                    self.clock.last_transport_sample = Some(start_abs_sample.saturating_sub(1));
                } else {
                    self.engine
                        .rescale_timings_q64(old_sps_q64, samples_per_step_base_q64);
                    if self.clock.variable_speed_active {
                        let old_virt = self.clock.sync_virtual_sample_pos_q64();
                        let q = old_virt / old_q32;
                        let r = old_virt % old_q32;
                        let scaled_virt = q
                            .saturating_mul(new_q32)
                            .saturating_add(r.saturating_mul(new_q32) / old_q32);
                        self.clock.store_virtual_sample_pos_q64(scaled_virt);
                    }
                    self.clock.last_processed_sample = Some(start_abs_sample.saturating_sub(1));
                    self.clock.last_transport_sample = Some(start_abs_sample.saturating_sub(1));
                }
            } else if start_abs_sample < last_sample {
                self.clock.reset();
                self.per_track_last_abs_step.fill(None);
                self.engine.deferred_events.clear();
                self.engine.deferred_cv_events.clear();
            } else if start_abs_sample > last_sample.saturating_add(1) {
                self.clock.last_processed_step = None;
                self.per_track_last_abs_step.fill(None);
            }
        }
        if self.clock.last_processed_step.is_none() {
            self.per_track_last_abs_step.fill(None);
        }

        let speed = self
            .transport_speed
            .clamp(MIN_TRANSPORT_SPEED, MAX_TRANSPORT_SPEED);
        let speed_abs = fast_absf(speed);
        if fast_absf(speed - DEFAULT_TRANSPORT_SPEED) > UNITY_SPEED_TOLERANCE_F32
            || self.clock.variable_speed_active
        {
            if !self.clock.variable_speed_active {
                self.clock.variable_speed_active = true;
                let init_sample = self
                    .clock
                    .last_transport_sample
                    .map_or_else(|| start_abs_sample.max(0), |s| (s + 1).max(0));
                self.clock
                    .store_virtual_sample_pos_q64(i128::from(init_sample) << Q64_SHIFT);
            }
            let virt_start_q64 = self.clock.sync_virtual_sample_pos_q64();
            if speed_abs <= HALT_SPEED_EPSILON {
                let beat_q64 = q64_div_to_q64(virt_start_q64, samples_per_beat_q64);
                self.current_position_beats = i128_q64_to_f64_soft_free(beat_q64);
                self.clock.last_transport_sample = Some(end_abs_sample);
                self.clock.last_processed_sample = Some(end_abs_sample);
                self.clock.last_samples_per_step_q64 = samples_per_step_base_q64;
                return;
            }

            let speed_q32 = f32_to_i64_q32_32_soft_free(speed);
            let speed_abs_q32 = speed_q32.abs().max(1);
            let speed_abs_q64 = i128::from(speed_abs_q32) << Q32_SHIFT;
            let virt_span_q64 = (i128::from(frames as i64) * i128::from(speed_q32)) << Q32_SHIFT;
            let scaled_sps_q64 = q64_div_to_q64(samples_per_step_base_q64, speed_abs_q64);
            let max_frame_i128 = frames.saturating_sub(1) as i128;
            let is_initial = self.clock.last_processed_step.is_none();

            let forward = speed > 0.0;
            let (virt_anchor_q64, virt_end_q64, step_delta) = if forward {
                let end = virt_start_q64
                    .saturating_add(virt_span_q64)
                    .saturating_sub(VIRTUAL_BOUNDARY_EPS_Q64)
                    .max(virt_start_q64);
                (virt_start_q64, end, 1_i64)
            } else {
                let first = virt_start_q64.saturating_sub(VIRTUAL_BOUNDARY_EPS_Q64);
                let end = virt_start_q64
                    .saturating_add(virt_span_q64)
                    .saturating_add(VIRTUAL_BOUNDARY_EPS_Q64)
                    .min(first);
                (first, end, -1_i64)
            };
            let start_step = virt_anchor_q64.div_euclid(samples_per_step_base_q64) as i64;
            let end_step = virt_end_q64.div_euclid(samples_per_step_base_q64) as i64;
            let needs_processing = self.clock.last_processed_step.is_none_or(|last_step| {
                if forward {
                    end_step > last_step
                } else {
                    end_step < last_step
                }
            });
            if needs_processing {
                let mut step_to_process = self
                    .clock
                    .last_processed_step
                    .map_or(start_step, |last_step| last_step + step_delta);
                let mut first_iter = is_initial;
                while if forward {
                    step_to_process <= end_step
                } else {
                    step_to_process >= end_step
                } {
                    let edge_step = if forward {
                        step_to_process
                    } else {
                        step_to_process + 1
                    };
                    let transition_virt_q64 =
                        i128::from(edge_step).saturating_mul(samples_per_step_base_q64);
                    let diff_q64 = if forward {
                        transition_virt_q64 - virt_start_q64
                    } else {
                        virt_start_q64 - transition_virt_q64
                    };
                    let frame_idx = if diff_q64 <= 0 {
                        0
                    } else {
                        ((diff_q64 + (speed_abs_q64 >> 1)) / speed_abs_q64).clamp(0, max_frame_i128)
                            as usize
                    };
                    self.dispatch_step_at_frame(
                        crate::modules::sequencer::process::StepTransitionParams {
                            abs_step: step_to_process,
                            frame_idx,
                            samples_per_step_base_q64: scaled_sps_q64,
                            is_initial_step: first_iter,
                        },
                        length_overrides,
                        &mut step_len_buf,
                        per_track_events,
                        per_track_cv_events,
                    );
                    first_iter = false;
                    step_to_process += step_delta;
                }
                self.clock.last_processed_step = Some(end_step);
            }
            self.process_scaled_tracks_varispeed(
                (forward, samples_per_step_base_q64, max_frame_i128),
                (virt_start_q64, virt_anchor_q64, virt_end_q64, speed_abs_q64),
                length_overrides,
                per_track_events,
                per_track_cv_events,
            );

            self.flush_mid_block_stopped_clip_tracks(frames, per_track_events);

            let next_virt_q64 = virt_start_q64.saturating_add(virt_span_q64);
            let start_beat_q64 = q64_div_to_q64(virt_start_q64, samples_per_beat_q64);
            let end_beat_q64 = q64_div_to_q64(next_virt_q64, samples_per_beat_q64);
            self.current_position_beats = i128_q64_to_f64_soft_free(start_beat_q64);
            self.evaluate_comping_zones(
                (start_beat_q64, end_beat_q64, speed_abs_q32),
                (samples_per_beat_q64, scaled_sps_q64, frames),
                per_track_events,
                per_track_cv_events,
                context,
            );
            self.clock.store_virtual_sample_pos_q64(next_virt_q64);
            self.clock.last_transport_sample = Some(end_abs_sample);
            self.clock.last_processed_sample = Some(end_abs_sample);
            self.clock.last_samples_per_step_q64 = samples_per_step_base_q64;
            return;
        }

        // 1. Process Step Transitions (once per block/step)
        let start_step = SequencerClock::get_step_at_sample_q64(
            start_abs_sample,
            samples_per_step_base_q64,
            0.0,
        );
        let end_step =
            SequencerClock::get_step_at_sample_q64(end_abs_sample, samples_per_step_base_q64, 0.0);
        if self
            .clock
            .last_processed_step
            .is_some_and(|last_step| end_step.saturating_add(1) < last_step)
        {
            self.clock.last_processed_step = None;
            self.per_track_last_abs_step.fill(None);
        }
        let is_initial = self.clock.last_processed_step.is_none();

        let needs_processing = match self.clock.last_processed_step {
            None => true,
            Some(last_step) => end_step > last_step,
        };

        if needs_processing {
            let mut step_to_process = match self.clock.last_processed_step {
                None => start_step,
                Some(last_step) => last_step + 1,
            };
            let mut first_iter = is_initial;

            while step_to_process <= end_step {
                let transition_abs_sample = SequencerClock::step_start_sample_q64(
                    step_to_process,
                    samples_per_step_base_q64,
                );
                let frame_idx = if transition_abs_sample <= start_abs_sample {
                    0
                } else {
                    (transition_abs_sample - start_abs_sample).min(frames as i64 - 1) as usize
                };
                self.dispatch_step_at_frame(
                    crate::modules::sequencer::process::StepTransitionParams {
                        abs_step: step_to_process,
                        frame_idx,
                        samples_per_step_base_q64,
                        is_initial_step: first_iter,
                    },
                    length_overrides,
                    &mut step_len_buf,
                    per_track_events,
                    per_track_cv_events,
                );
                first_iter = false;
                step_to_process += 1;
            }

            self.clock.last_processed_step = Some(end_step);
        }

        // 1b. Process tracks with non-unity `time_division` on their own exact scaled step grid
        // so `time_division > 1.0` triggers ALL steps at scaled speed instead of skipping odd steps.
        self.process_scaled_tracks_unity_speed(
            (start_abs_sample, end_abs_sample, frames),
            samples_per_step_base_q64,
            length_overrides,
            per_track_events,
            per_track_cv_events,
        );
        self.flush_mid_block_stopped_clip_tracks(frames, per_track_events);

        // 2. Process Comping / Timeline (once per track per block)
        let start_beat_q64 = q64_div_to_q64(
            i128::from(start_abs_sample) << Q64_SHIFT,
            samples_per_beat_q64,
        );
        self.current_position_beats = i128_q64_to_f64_soft_free(start_beat_q64);
        let end_beat_q64 = q64_div_to_q64(
            i128::from(start_abs_sample.saturating_add(frames as i64)) << Q64_SHIFT,
            samples_per_beat_q64,
        );
        self.evaluate_comping_zones(
            (start_beat_q64, end_beat_q64, Q32_ONE_I64),
            (samples_per_beat_q64, samples_per_step_base_q64, frames),
            per_track_events,
            per_track_cv_events,
            context,
        );
        self.clock.last_processed_sample = Some(end_abs_sample);
        self.clock.last_samples_per_step_q64 = samples_per_step_base_q64;
    }

    fn resolve_scaled_track_at_frame(
        &mut self,
        track_idx: usize,
        frame_idx: usize,
        samples_per_step_base_q64: i128,
    ) -> Option<(usize, i128, bool)> {
        use crate::modules::sequencer::process::{UNITY_TIME_DIV_EPSILON, sanitize_time_division};
        let current_override = self.pattern_override_at_frame(track_idx, frame_idx);
        let track_pattern_index = match current_override {
            Some(idx) if idx < 0 => {
                self.per_track_last_abs_step[track_idx] = None;
                return None;
            }
            Some(idx) => idx as usize,
            None => self.current_pattern_index,
        };
        let raw_div = self
            .sequence_data
            .tracks
            .get(track_idx)
            .and_then(|t| t.patterns.get(track_pattern_index))
            .map(|p| p.time_division)?;
        let safe_div = sanitize_time_division(raw_div);
        if (safe_div - 1.0).abs() <= UNITY_TIME_DIV_EPSILON {
            self.per_track_last_abs_step[track_idx] = None;
            self.per_track_last_time_div_bits[track_idx] = 1.0_f32.to_bits();
            return None;
        }
        let div_bits = safe_div.to_bits();
        if self.per_track_last_time_div_bits[track_idx] != div_bits {
            self.per_track_last_time_div_bits[track_idx] = div_bits;
            self.per_track_last_abs_step[track_idx] = None;
        }
        let prev_override = self.last_pattern_overrides[track_idx];
        let clip_just_launched =
            current_override != prev_override && current_override.is_some_and(|idx| idx >= 0);
        self.last_pattern_overrides[track_idx] = current_override;
        if clip_just_launched {
            self.per_track_last_abs_step[track_idx] = None;
        }
        let div_q64 = i128::from(f32_to_i64_q32_32_soft_free(safe_div).max(1)) << Q32_SHIFT;
        let track_sps_q64 = q64_div_to_q64(samples_per_step_base_q64, div_q64).max(1);
        Some((track_pattern_index, track_sps_q64, clip_just_launched))
    }

    fn fire_scaled_step_at_frame(
        &mut self,
        (track_idx, step, frame_idx): (usize, i64, usize),
        (samples_per_step_base_q64, speed_abs_q64): (i128, Option<i128>),
        state: &mut (usize, i128, bool),
        length_overrides: &[Option<usize>],
        per_track_events: &mut [Vec<TimedMidiEvent>],
        per_track_cv_events: &mut [Vec<TimedCvEvent>],
    ) -> bool {
        if frame_idx > 0 {
            let Some((next_pat, next_sps, launched_now)) =
                self.resolve_scaled_track_at_frame(track_idx, frame_idx, samples_per_step_base_q64)
            else {
                return false;
            };
            state.0 = next_pat;
            state.1 = next_sps;
            state.2 |= launched_now;
        }
        let eff_sps_q64 = speed_abs_q64.map_or(state.1, |sp| q64_div_to_q64(state.1, sp).max(1));
        let length_override = self.length_override_at_frame(track_idx, frame_idx, length_overrides);
        self.trigger_single_track_step(
            crate::modules::sequencer::process::TrackStepParams {
                track_idx,
                track_pattern_index: state.0,
                effective_abs_step: step,
                frame_idx,
                track_sps_q64: eff_sps_q64,
                clip_just_launched: state.2,
                length_override,
            },
            per_track_events,
            per_track_cv_events,
        );
        state.2 = false;
        true
    }

    #[inline(never)]
    fn process_scaled_tracks_unity_speed(
        &mut self,
        (start_abs_sample, end_abs_sample, frames): (i64, i64, usize),
        samples_per_step_base_q64: i128,
        length_overrides: &[Option<usize>],
        per_track_events: &mut [Vec<TimedMidiEvent>],
        per_track_cv_events: &mut [Vec<TimedCvEvent>],
    ) {
        let max_frame_i64 = frames.saturating_sub(1) as i64;
        for track_idx in 0..self.track_count {
            let Some(mut state) =
                self.resolve_scaled_track_at_frame(track_idx, 0, samples_per_step_base_q64)
            else {
                continue;
            };
            let t_start = SequencerClock::get_step_at_sample_q64(start_abs_sample, state.1, 0.0);
            let t_end = SequencerClock::get_step_at_sample_q64(end_abs_sample, state.1, 0.0);
            if self.per_track_last_abs_step[track_idx]
                .is_some_and(|last| t_end.saturating_add(1) < last)
            {
                self.per_track_last_abs_step[track_idx] = None;
            }
            let last_opt = self.per_track_last_abs_step[track_idx];
            if last_opt.is_some_and(|last| t_end <= last) {
                continue;
            }
            let mut step = last_opt.map_or(t_start, |last| last + 1);
            let mut last_fired = None;
            while step <= t_end {
                let transition_abs = SequencerClock::step_start_sample_q64(step, state.1);
                let frame_idx = if transition_abs <= start_abs_sample {
                    0
                } else {
                    (transition_abs - start_abs_sample).min(max_frame_i64) as usize
                };
                if !self.fire_scaled_step_at_frame(
                    (track_idx, step, frame_idx),
                    (samples_per_step_base_q64, None),
                    &mut state,
                    length_overrides,
                    per_track_events,
                    per_track_cv_events,
                ) {
                    break;
                }
                last_fired = Some(step);
                step += 1;
            }
            if let Some(done) = last_fired {
                self.per_track_last_abs_step[track_idx] = Some(done);
            }
        }
    }

    #[inline(never)]
    fn process_scaled_tracks_varispeed(
        &mut self,
        (forward, samples_per_step_base_q64, max_frame_i128): (bool, i128, i128),
        (virt_start_q64, virt_anchor_q64, virt_end_q64, speed_abs_q64): (i128, i128, i128, i128),
        length_overrides: &[Option<usize>],
        per_track_events: &mut [Vec<TimedMidiEvent>],
        per_track_cv_events: &mut [Vec<TimedCvEvent>],
    ) {
        for track_idx in 0..self.track_count {
            let Some(mut state) =
                self.resolve_scaled_track_at_frame(track_idx, 0, samples_per_step_base_q64)
            else {
                continue;
            };
            let t_start = virt_anchor_q64.div_euclid(state.1) as i64;
            let t_end = virt_end_q64.div_euclid(state.1) as i64;
            let last_opt = self.per_track_last_abs_step[track_idx];
            if last_opt.is_some_and(|last| {
                if forward {
                    t_end <= last
                } else {
                    t_end >= last
                }
            }) {
                continue;
            }
            let step_delta = if forward { 1_i64 } else { -1_i64 };
            let mut step = last_opt.map_or(t_start, |last| last + step_delta);
            let mut last_fired = None;
            while if forward {
                step <= t_end
            } else {
                step >= t_end
            } {
                let edge_step = if forward { step } else { step + 1 };
                let transition_virt_q64 = i128::from(edge_step).saturating_mul(state.1);
                let diff_q64 = if forward {
                    transition_virt_q64 - virt_start_q64
                } else {
                    virt_start_q64 - transition_virt_q64
                };
                let frame_idx = if diff_q64 <= 0 {
                    0
                } else {
                    ((diff_q64 + (speed_abs_q64 >> 1)) / speed_abs_q64).clamp(0, max_frame_i128)
                        as usize
                };
                if !self.fire_scaled_step_at_frame(
                    (track_idx, step, frame_idx),
                    (samples_per_step_base_q64, Some(speed_abs_q64)),
                    &mut state,
                    length_overrides,
                    per_track_events,
                    per_track_cv_events,
                ) {
                    break;
                }
                last_fired = Some(step);
                step += step_delta;
            }
            if let Some(done) = last_fired {
                self.per_track_last_abs_step[track_idx] = Some(done);
            }
        }
    }

    #[inline(never)]
    fn evaluate_comping_zones(
        &mut self,
        (start_beat_q64, end_beat_q64, speed_abs_q32): (i128, i128, i64),
        (samples_per_beat_q64, samples_per_step_base_q64, frames): (i128, i128, usize),
        per_track_events: &mut [Vec<TimedMidiEvent>],
        per_track_cv_events: &mut [Vec<TimedCvEvent>],
        context: &crate::graph::ProcessContext<'_>,
    ) {
        let max_frame_i64 = frames.saturating_sub(1) as i64;
        let scaled_spb_q64 = if speed_abs_q32 == Q32_ONE_I64 {
            samples_per_beat_q64
        } else {
            q64_div_to_q64(
                samples_per_beat_q64,
                i128::from(speed_abs_q32.max(1)) << Q32_SHIFT,
            )
        };
        for track_idx in 0..self.track_count {
            let zone_count = self
                .sequence_data
                .tracks
                .get(track_idx)
                .map_or(0, |t| t.comping.active_zones.len());

            for zi in 0..zone_count {
                let zone = self.sequence_data.tracks[track_idx].comping.active_zones[zi].clone();
                let zone_start_q64 = f64_to_i128_q64_soft_free(zone.start_beat);
                let crossed_offset_q64 = if end_beat_q64 >= start_beat_q64 {
                    (zone_start_q64 >= start_beat_q64 && zone_start_q64 < end_beat_q64)
                        .then_some(zone_start_q64 - start_beat_q64)
                } else {
                    (zone_start_q64 > end_beat_q64 && zone_start_q64 <= start_beat_q64)
                        .then_some(start_beat_q64 - zone_start_q64)
                };
                if let Some(beat_dist_q64) = crossed_offset_q64 {
                    let frame_idx = q64_mul_to_rounded_i64(beat_dist_q64, scaled_spb_q64)
                        .clamp(0, max_frame_i64) as usize;
                    self.trigger_comp_zone(TriggerCompZoneContext {
                        zone: &zone,
                        track_idx,
                        frame_idx,
                        samples_per_step_base_q64,
                        per_track_events,
                        per_track_cv_events,
                        context,
                    });
                }
            }
        }
    }

    fn trigger_comp_zone(&mut self, ctx: TriggerCompZoneContext) {
        let zone = ctx.zone;
        let track_idx = ctx.track_idx;
        let frame_idx = ctx.frame_idx;
        let samples_per_step_base_q64 = ctx.samples_per_step_base_q64;
        let per_track_events = ctx.per_track_events;
        let per_track_cv_events = ctx.per_track_cv_events;
        let context = ctx.context;

        // Find the region with zone.take_id
        if let Some(track) = self.sequence_data.tracks.get(track_idx)
            && let Some(region) = track
                .comping
                .lanes
                .iter()
                .flat_map(|l| &l.regions)
                .find(|r| r.id == zone.take_id)
        {
            let mut ctx = crate::modules::sequencer::engine::TriggerContext {
                data: &self.sequence_data,
                track_idx,
                pattern_index: self.current_pattern_index,
                step: 0,
                frame_idx,
                samples_per_step: i128_q64_to_f64_soft_free(samples_per_step_base_q64),
                swing: 0.0,
                humanize: 0.0,
                transpose: 0,
                active_harmony: None,
                velocity_multiplier: 1.0,
                per_track_events,
                per_track_cv_events,
            };

            let fade_in_beats = f64_to_f32_soft_free(zone.fade_in_beats);
            let fade_out_beats = f64_to_f32_soft_free(zone.fade_out_beats)
                .min(f64_to_f32_soft_free(zone.length_beats));

            let beats_per_sec = context.transport.bpm / SECONDS_PER_MINUTE_F32;
            let timing = frame_idx as u32;

            let region_len = f64_to_f32_soft_free(region.length_beats);
            let normalized_offset = if region_len > 0.0 {
                f64_to_f32_soft_free(region.media_offset_beats) / region_len
            } else {
                0.0
            };
            for (controller, value) in [
                (73_u8, fade_in_beats / beats_per_sec),
                (72_u8, fade_out_beats / beats_per_sec),
                (103_u8, normalized_offset),
            ] {
                ctx.per_track_events[track_idx].push(TimedMidiEvent {
                    timing,
                    event: MidiEvent::ControlChange {
                        channel: 0,
                        controller,
                        value,
                    },
                });
            }

            self.engine
                .trigger_comp_region(&mut ctx, region, zone.length_beats);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        data_model::{NoteEvent, SequencerData},
        graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext, Transport},
        modules::clip_launcher::CLIP_STOPPED_CV,
    };

    const TEST_SR_HZ: f64 = 48_000.0;
    const TEST_BPM: f32 = 120.0;
    const TEST_FRAMES: usize = 64;
    const BASE_SAMPLES_PER_STEP: i64 = 6_000;
    const DOUBLE_SPEED_SAMPLES_PER_STEP: i64 = 3_000;
    const PATTERN_LEN: usize = 16;
    const INITIAL_SCALED_STEP: i64 = 10;
    const ADVANCE_BASE_STEPS: i64 = 10_000;

    fn make_override_batch(
        pool: &mut AudioBufferPool,
        track_count: usize,
        override_cv: f32,
    ) -> DataBatch {
        let port_idx = 11 + track_count;
        let port_count = port_idx + 1;
        let mut batch = DataBatch::with_capacity_and_pool(port_count, pool);
        for _ in 0..port_count {
            batch.push_with_pool(DataValue::None, pool);
        }
        batch.set(port_idx, DataValue::Control(override_cv), pool);
        batch
    }

    fn count_track_note_ons(out: &DataBatch, track_idx: usize) -> usize {
        let Some(DataValue::Midi(midi)) = out.get(track_idx) else {
            return 0;
        };
        midi.as_vec()
            .iter()
            .filter(|ev| {
                matches!(
                    ev.event,
                    MidiEvent::NoteOn { velocity, .. } if velocity > 0.0
                )
            })
            .count()
    }

    fn run_block_at(
        seq: &mut SequencerNode,
        batch: DataBatch,
        position_samples: i64,
        pool: &mut AudioBufferPool,
    ) -> DataBatch {
        let transport = Transport {
            playing: true,
            bpm: TEST_BPM,
            position_samples,
            ..Transport::default()
        };
        let ctx = ProcessContext {
            transport: &transport,
            sample_rate: TEST_SR_HZ,
            ..ProcessContext::default()
        };
        seq.process_buffer_impl(batch, TEST_FRAMES, pool, &ctx)
    }

    fn fill_track_pattern(pat: &mut crate::data_model::Pattern, div: f32, note: u8) {
        pat.length = PATTERN_LEN;
        pat.time_division = div;
        for step in 0..PATTERN_LEN {
            pat.add_note(NoteEvent {
                step: step as f32,
                note,
                velocity: 0.9,
                duration: 0.5,
                trigger: true,
                ..NoteEvent::default()
            });
        }
    }

    #[test]
    fn test_stopped_scaled_clip_relaunch_does_not_explode_steps() {
        let mut data = SequencerData::default();
        data.resize_tracks(1);
        fill_track_pattern(&mut data.tracks[0].patterns[0], 2.0, 60);

        let mut seq = SequencerNode::default();
        seq.track_count = 1;
        seq.sequence_data = data;

        let mut pool = AudioBufferPool::new();
        let initial_sample = INITIAL_SCALED_STEP * DOUBLE_SPEED_SAMPLES_PER_STEP;

        let out1 = run_block_at(
            &mut seq,
            make_override_batch(&mut pool, 1, 0.0),
            initial_sample,
            &mut pool,
        );
        assert_eq!(count_track_note_ons(&out1, 0), 1);
        assert_eq!(seq.per_track_last_abs_step[0], Some(INITIAL_SCALED_STEP));
        out1.return_to_pool(&mut pool);

        let out2 = run_block_at(
            &mut seq,
            make_override_batch(&mut pool, 1, CLIP_STOPPED_CV),
            initial_sample + TEST_FRAMES as i64,
            &mut pool,
        );
        assert_eq!(count_track_note_ons(&out2, 0), 0);
        assert!(seq.per_track_last_abs_step[0].is_none());
        out2.return_to_pool(&mut pool);

        let far_sample = initial_sample + ADVANCE_BASE_STEPS * BASE_SAMPLES_PER_STEP;
        let out3 = run_block_at(
            &mut seq,
            make_override_batch(&mut pool, 1, CLIP_STOPPED_CV),
            far_sample,
            &mut pool,
        );
        assert_eq!(count_track_note_ons(&out3, 0), 0);
        assert!(seq.per_track_last_abs_step[0].is_none());
        out3.return_to_pool(&mut pool);

        let out4 = run_block_at(
            &mut seq,
            make_override_batch(&mut pool, 1, 0.0),
            far_sample + TEST_FRAMES as i64,
            &mut pool,
        );
        assert_eq!(
            count_track_note_ons(&out4, 0),
            1,
            "re-launching a stopped time_division=2.0 clip after 10,000 steps must emit only the current block's step"
        );
        out4.return_to_pool(&mut pool);
    }

    #[test]
    fn test_forward_transport_jump_does_not_fire_catchup_steps() {
        let mut data = SequencerData::default();
        data.resize_tracks(2);
        for (track_idx, div) in [(0usize, 1.0_f32), (1usize, 2.0_f32)] {
            fill_track_pattern(
                &mut data.tracks[track_idx].patterns[0],
                div,
                60 + track_idx as u8,
            );
        }

        let mut seq = SequencerNode::default();
        seq.track_count = 2;
        seq.sequence_data = data;

        let mut pool = AudioBufferPool::new();
        let out0 = run_block_at(&mut seq, DataBatch::default(), 0, &mut pool);
        assert_eq!(count_track_note_ons(&out0, 0), 1);
        assert_eq!(count_track_note_ons(&out0, 1), 1);
        out0.return_to_pool(&mut pool);

        let jump_sample = ADVANCE_BASE_STEPS * BASE_SAMPLES_PER_STEP;
        let out1 = run_block_at(&mut seq, DataBatch::default(), jump_sample, &mut pool);
        assert_eq!(
            count_track_note_ons(&out1, 0),
            1,
            "forward transport seek on unity track must emit only the current block's step"
        );
        assert_eq!(
            count_track_note_ons(&out1, 1),
            1,
            "forward transport seek on time_division=2.0 track must emit only the current block's step"
        );
        out1.return_to_pool(&mut pool);
    }
}
