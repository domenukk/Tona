use alloc::vec::Vec;

use super::WriteOutputsContext;
use crate::{
    events::{TimedCvEvent, TimedMidiEvent},
    fast_math::{
        Q32_ONE_I64, Q32_SHIFT, Q64_SHIFT, f32_to_i64_q32_32_soft_free, f64_to_f32_soft_free,
        f64_to_i128_q64_soft_free, i64_q32_32_to_f32_soft_free, ieee754::fast_absf, q64_div_to_q64,
        ratio_f32_to_q64_soft_free, u64_to_f64_soft_free,
    },
    graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext},
    modules::sequencer::node::{
        HALT_SPEED_EPSILON, MAX_TRANSPORT_SPEED, MIN_TRANSPORT_SPEED, SequencerNode,
    },
};

const AUTOMATION_STEPS_PER_BEAT_U64: u64 = 4;

impl SequencerNode {
    #[inline(never)]
    pub(crate) fn write_outputs(&mut self, ctx: WriteOutputsContext) {
        let outputs = ctx.outputs;
        let pool = ctx.pool;
        let per_track_events = ctx.per_track_events;
        let per_track_cv_events = ctx.per_track_cv_events;
        let frames = ctx.frames;
        let samples_per_beat_q64 = ctx.samples_per_beat_q64;
        let start_abs_sample = ctx.start_abs_sample;
        let context = ctx.context;
        for (i, events) in per_track_events.iter().enumerate().take(self.track_count) {
            if !events.is_empty() {
                let mut buf = pool.get_midi_buffer();
                buf.as_vec_mut().extend(events.iter().copied());
                outputs.set(i, crate::graph::DataValue::Midi(buf), pool);
            }
        }

        #[cfg(feature = "std")]
        let emit_control_vol = context.realtime_safety_checks
            && (crate::safety::is_in_real_time_context() || context.budget_micros > 0);
        #[cfg(not(feature = "std"))]
        let emit_control_vol = context.realtime_safety_checks
            || cfg!(feature = "embedded-dsp")
            || cfg!(target_os = "none");
        for (i, events) in per_track_cv_events
            .iter()
            .enumerate()
            .take(self.track_count)
        {
            self.write_track_cv_and_vol(
                i,
                events,
                outputs,
                pool,
                (
                    frames,
                    samples_per_beat_q64,
                    context.transport.playing,
                    emit_control_vol,
                ),
            );
        }

        // Populate legacy aliases
        self.write_legacy_aliases(outputs, pool, per_track_events);

        // Evaluate dynamic automation ports
        self.write_dynamic_automation(
            outputs,
            pool,
            frames,
            samples_per_beat_q64,
            start_abs_sample,
            context,
        );
    }

    fn write_track_cv_and_vol(
        &mut self,
        track_idx: usize,
        events: &[TimedCvEvent],
        outputs: &mut DataBatch,
        pool: &mut AudioBufferPool,
        (frames, samples_per_beat_q64, is_playing, emit_control_vol): (usize, i128, bool, bool),
    ) {
        let mut last_cv1 = self.current_cv[track_idx].0;
        let mut last_cv2 = self.current_cv[track_idx].1;

        Self::populate_cv_lane(&mut self.cv1_lanes[track_idx], events, last_cv1, |ev| {
            ev.cv1
        });
        Self::populate_cv_lane(&mut self.cv2_lanes[track_idx], events, last_cv2, |ev| {
            ev.cv2
        });

        Self::write_cv_output_buffer(
            &self.cv1_lanes[track_idx],
            events,
            last_cv1,
            self.track_count + track_idx,
            outputs,
            pool,
            frames,
        );
        Self::write_cv_output_buffer(
            &self.cv2_lanes[track_idx],
            events,
            last_cv2,
            self.track_count * 2 + track_idx,
            outputs,
            pool,
            frames,
        );

        if let Some(last_event) = events.last() {
            last_cv1 = last_event.cv1;
            last_cv2 = last_event.cv2;
        }
        self.current_cv[track_idx] = (last_cv1, last_cv2);

        let has_comping_zones = self
            .sequence_data
            .tracks
            .get(track_idx)
            .is_some_and(|t| !t.comping.active_zones.is_empty());
        if emit_control_vol && !has_comping_zones {
            outputs[self.track_count * 3 + track_idx] = DataValue::Control(1.0);
        } else {
            let vol_buf = self.compute_comping_volume(
                track_idx,
                frames,
                samples_per_beat_q64,
                is_playing,
                pool,
            );
            outputs[self.track_count * 3 + track_idx] = DataValue::Audio(vol_buf);
        }
    }

    /// Populates a CV automation lane from timed events using sample-accurate hold steps.
    fn populate_cv_lane(
        lane: &mut crate::data_model::AutomationLane<f32>,
        events: &[TimedCvEvent],
        last_value: f32,
        extract_cv: impl Fn(&TimedCvEvent) -> f32,
    ) {
        lane.points.clear();
        if !events.is_empty() {
            lane.points.push(crate::data_model::AutomationPoint {
                position_beats: 0.0,
                value: last_value,
                curve: crate::data_model::CurveType::Hold,
            });
            for ev in events {
                lane.points.push(crate::data_model::AutomationPoint {
                    position_beats: u64_to_f64_soft_free(u64::from(ev.timing)),
                    value: extract_cv(ev),
                    curve: crate::data_model::CurveType::Hold,
                });
            }
        }
    }

    /// Writes a single CV output buffer (either CV1 or CV2) to the output batch.
    fn write_cv_output_buffer(
        lane: &crate::data_model::AutomationLane<f32>,
        events: &[TimedCvEvent],
        last_value: f32,
        output_idx: usize,
        outputs: &mut DataBatch,
        pool: &mut AudioBufferPool,
        frames: usize,
    ) {
        if events.is_empty() && last_value == 0.0 {
            outputs[output_idx] = DataValue::None;
        } else {
            crate::logging::debug!(
                "WRITE CV OUTPUT: output_idx={}, events_len={}, last_val={}",
                output_idx,
                events.len(),
                last_value
            );
            let mut buf = pool.get_automation_buffer(frames);
            let raw = buf.as_raw_mut();
            if events.is_empty() {
                raw.fill(last_value);
            } else {
                lane.evaluate_block_q32(0, Q32_ONE_I64, frames, raw);
            }
            outputs[output_idx] = DataValue::Automation(buf);
        }
    }

    /// Computes the comping volume buffer for a track (handles fade-in/fade-out zones).
    fn compute_comping_volume(
        &self,
        track_idx: usize,
        frames: usize,
        samples_per_beat_q64: i128,
        is_playing: bool,
        pool: &mut AudioBufferPool,
    ) -> crate::graph::AudioBuffer {
        let mut vol_buf = pool.get_audio_buffer(frames, 1);
        let vol_raw = vol_buf.as_raw_mut();
        vol_raw.fill(1.0);

        if let Some(comp_state) = self
            .sequence_data
            .tracks
            .get(track_idx)
            .map(|t| &t.comping)
            .filter(|c| !c.active_zones.is_empty())
        {
            crate::logging::debug!("Comping active for track {track_idx}");
            vol_raw.fill(0.0);
            let clamped_speed = self
                .transport_speed
                .clamp(MIN_TRANSPORT_SPEED, MAX_TRANSPORT_SPEED);
            let eff_speed = if !is_playing || fast_absf(clamped_speed) <= HALT_SPEED_EPSILON {
                0.0
            } else {
                clamped_speed
            };
            let beat_start_q64 = f64_to_i128_q64_soft_free(self.current_position_beats);
            let eff_speed_q64 = i128::from(f32_to_i64_q32_32_soft_free(eff_speed)) << Q32_SHIFT;
            let beats_per_frame_q64 = q64_div_to_q64(eff_speed_q64, samples_per_beat_q64);
            let beat_end_q64 = beat_start_q64
                .saturating_add(i128::from(frames as i64).saturating_mul(beats_per_frame_q64));
            let min_block_beat_q64 = beat_start_q64.min(beat_end_q64);
            let max_block_beat_q64 = beat_start_q64.max(beat_end_q64);

            for zone in &comp_state.active_zones {
                let zone_start_q64 = f64_to_i128_q64_soft_free(zone.start_beat);
                let zone_len_q64 = f64_to_i128_q64_soft_free(zone.length_beats);
                let zone_end_q64 = zone_start_q64.saturating_add(zone_len_q64);

                if max_block_beat_q64 >= zone_start_q64 && min_block_beat_q64 <= zone_end_q64 {
                    let fade_out_q64 = f64_to_i128_q64_soft_free(zone.fade_out_beats);
                    let fade_in_q64 = f64_to_i128_q64_soft_free(zone.fade_in_beats);
                    let fade_out_f32 = f64_to_f32_soft_free(zone.fade_out_beats);
                    let fade_in_f32 = f64_to_f32_soft_free(zone.fade_in_beats);
                    let fade_out_start_q64 = zone_end_q64.saturating_sub(fade_out_q64);
                    let fade_in_end_q64 = zone_start_q64.saturating_add(fade_in_q64);

                    let mut frame_beat_q64 = beat_start_q64;
                    for vol_sample in vol_raw.iter_mut().take(frames) {
                        if frame_beat_q64 >= zone_start_q64 && frame_beat_q64 < zone_end_q64 {
                            let vol = if fade_out_q64 > 0 && frame_beat_q64 > fade_out_start_q64 {
                                let rem_q32 = ((zone_end_q64 - frame_beat_q64) >> Q32_SHIFT) as i64;
                                i64_q32_32_to_f32_soft_free(rem_q32) / fade_out_f32
                            } else if fade_in_q64 > 0 && frame_beat_q64 < fade_in_end_q64 {
                                let rel_q32 =
                                    ((frame_beat_q64 - zone_start_q64) >> Q32_SHIFT) as i64;
                                i64_q32_32_to_f32_soft_free(rel_q32) / fade_in_f32
                            } else {
                                1.0_f32
                            };
                            *vol_sample += vol;
                        }
                        frame_beat_q64 = frame_beat_q64.saturating_add(beats_per_frame_q64);
                    }
                }
            }
            for vol_sample in vol_raw.iter_mut().take(frames) {
                *vol_sample = vol_sample.min(1.0);
            }
        }

        vol_buf
    }

    fn write_legacy_aliases(
        &self,
        outputs: &mut DataBatch,
        pool: &mut AudioBufferPool,
        per_track_events: &[Vec<TimedMidiEvent>],
    ) {
        for i in 0..8 {
            if let Some(events) = per_track_events.get(i)
                && !events.is_empty()
            {
                let mut buf = pool.get_midi_buffer();
                buf.as_vec_mut().extend(events.iter().copied());
                outputs[self.track_count * 4 + i] = DataValue::Midi(buf);
            }
        }

        for i in 0..8 {
            if let Some(events) = per_track_events.get(i + 8)
                && !events.is_empty()
            {
                let mut buf = pool.get_midi_buffer();
                buf.as_vec_mut().extend(events.iter().copied());
                outputs[self.track_count * 4 + 8 + i] = DataValue::Midi(buf);
            }
        }

        if let Some(events_0) = per_track_events.first()
            && !events_0.is_empty()
        {
            let mut buf = pool.get_midi_buffer();
            buf.as_vec_mut().extend(events_0.iter().copied());
            if outputs.len() > self.track_count * 4 + 16 {
                outputs[self.track_count * 4 + 16] = DataValue::Midi(buf);
            }
        }
    }

    #[must_use]
    fn scale_normalized_automation_value(param_name: &str, value: f32) -> f32 {
        const MIN_CUTOFF_HZ: f32 = 20.0;
        const CUTOFF_SPAN_RATIO: f32 = 1000.0;
        const MAX_LADDER_RES_SCALE: f32 = 4.0;
        const MAX_LADDER_DRIVE_SCALE: f32 = 10.0;

        let v = value.clamp(0.0, 1.0);
        match param_name {
            "cutoff" | "filter" | "filter_cutoff" | "thru_cutoff" => {
                MIN_CUTOFF_HZ * libm::powf(CUTOFF_SPAN_RATIO, v)
            }
            "resonance" | "res" | "filter_res" | "filter_resonance" | "thru_resonance" => {
                v * MAX_LADDER_RES_SCALE
            }
            "drive" | "filter_drive" | "thru_drive" => v * MAX_LADDER_DRIVE_SCALE,
            _ => value,
        }
    }

    fn write_dynamic_automation(
        &self,
        outputs: &mut DataBatch,
        pool: &mut AudioBufferPool,
        frames: usize,
        samples_per_beat_q64: i128,
        start_abs_sample: i64,
        context: &ProcessContext<'_>,
    ) {
        const MIN_TIME_DIVISION: f32 = 0.0625;

        let clamped_speed = self
            .transport_speed
            .clamp(MIN_TRANSPORT_SPEED, MAX_TRANSPORT_SPEED);
        let eff_speed =
            if !context.transport.playing || fast_absf(clamped_speed) <= HALT_SPEED_EPSILON {
                0.0
            } else {
                clamped_speed
            };
        let start_beats_q64 = if context.transport.playing {
            f64_to_i128_q64_soft_free(self.current_position_beats)
        } else if self.clock.variable_speed_active {
            q64_div_to_q64(
                f64_to_i128_q64_soft_free(self.clock.virtual_sample_pos),
                samples_per_beat_q64,
            )
        } else {
            q64_div_to_q64(
                i128::from(start_abs_sample) << Q64_SHIFT,
                samples_per_beat_q64,
            )
        };
        let eff_speed_q64 = i128::from(f32_to_i64_q32_32_soft_free(eff_speed)) << Q32_SHIFT;
        let beats_per_sample_q64 = q64_div_to_q64(eff_speed_q64, samples_per_beat_q64);

        let base_output_idx = self.track_count * 4 + 18;
        for (i, target) in self.automation_targets.iter().enumerate() {
            let (target_track_opt, param_name) = Self::parse_automation_target(target);
            let matched = if let Some(track_idx) = target_track_opt {
                self.find_active_track_automation_lane(track_idx, target, Some(param_name))
            } else {
                (0..self.track_count).find_map(|track_idx| {
                    self.find_active_track_automation_lane(track_idx, target, None)
                })
            };

            if let Some((pattern, lane)) = matched {
                let eff_steps = self
                    .length_override
                    .unwrap_or(if pattern.length == 0 {
                        self.default_steps
                    } else {
                        pattern.length
                    })
                    .max(1);
                let div = pattern.time_division.max(MIN_TIME_DIVISION);
                let pattern_len_beats_q64 = ratio_f32_to_q64_soft_free(
                    eff_steps as u128,
                    1.0,
                    1.0,
                    AUTOMATION_STEPS_PER_BEAT_U64,
                    div,
                );
                let is_normalized = !lane.points.is_empty()
                    && lane.points.iter().all(|p| (0.0..=1.0).contains(&p.value));

                let mut buf = pool.get_audio_buffer(frames, 1);
                let raw = buf.as_raw_mut();
                let mut last_idx = 0usize;
                let mut prev_wrapped_q32 = i64::MIN;
                let mut raw_beat_q64 = start_beats_q64;
                for out_sample in raw.iter_mut().take(frames) {
                    let wrapped_q64 = if pattern_len_beats_q64 > 0 {
                        raw_beat_q64.rem_euclid(pattern_len_beats_q64)
                    } else {
                        raw_beat_q64
                    };
                    let wrapped_q32 = (wrapped_q64 >> Q32_SHIFT) as i64;
                    if wrapped_q32 < prev_wrapped_q32 {
                        last_idx = 0;
                    }
                    prev_wrapped_q32 = wrapped_q32;
                    let val = lane.evaluate_single_q32(wrapped_q32, &mut last_idx);
                    *out_sample = if is_normalized {
                        Self::scale_normalized_automation_value(param_name, val)
                    } else {
                        val
                    };
                    raw_beat_q64 = raw_beat_q64.saturating_add(beats_per_sample_q64);
                }
                outputs[base_output_idx + i] = DataValue::Audio(buf);
            }
        }
    }
}
