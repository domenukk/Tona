use alloc::vec::Vec;

use super::{
    DeferredTrackCvEvent, DeferredTrackMidiEvent, PendingNote, SequencerEngine, TriggerContext,
};
use crate::{
    data_model::SequencerData,
    events::{MidiEvent, TimedCvEvent, TimedMidiEvent},
    fast_math::{
        Q32_SHIFT, f32_to_i64_q32_32_soft_free, f64_is_nan_soft_free, f64_to_f32_soft_free,
        f64_to_i64_q32_32_soft_free, i64_q32_32_to_f32_soft_free, i64_q32_32_to_f64_soft_free,
        ieee754::fast_absf, q32_mul_i64, q32_round_int,
    },
};

const MIN_PROGRESS_DENOM_SAMPLES: f32 = 0.001;
const STEPS_PER_BEAT_I64: i64 = 4;

impl SequencerEngine {
    /// Triggers notes from a specific comping region.
    pub fn trigger_comp_region(
        &mut self,
        ctx: &mut TriggerContext<'_>,
        region: &crate::data_model::TakeRegion,
        length_beats: f64,
    ) {
        if !Self::is_track_audible(ctx.data, ctx.track_idx) {
            return;
        }

        let sps_q32 = f64_to_i64_q32_32_soft_free(ctx.samples_per_step);
        if region.notes.is_empty() {
            let channel = self.next_mpe_channel;
            self.next_mpe_channel = if self.next_mpe_channel >= 15 {
                1
            } else {
                self.next_mpe_channel + 1
            };
            // Fallback to legacy behavior
            let note_str = region.id.split('_').nth(1).unwrap_or("60");
            let note: u8 = note_str.parse().unwrap_or(60);

            let duration_steps_q32 =
                f64_to_i64_q32_32_soft_free(length_beats).saturating_mul(STEPS_PER_BEAT_I64);
            let duration_samples_q32 = q32_mul_i64(duration_steps_q32, sps_q32);

            let final_note = Self::calculate_pitch_for_track(
                ctx.data,
                ctx.track_idx,
                note,
                0,
                ctx.transpose,
                ctx.active_harmony,
            );
            let final_velocity = (1.0 * ctx.velocity_multiplier).clamp(0.0, 1.0);

            if ctx.track_idx < ctx.per_track_events.len() {
                let timing = ctx.frame_idx.min(u32::MAX as usize) as u32;
                ctx.per_track_events[ctx.track_idx].push(TimedMidiEvent {
                    timing,
                    event: MidiEvent::NoteOn {
                        note: final_note,
                        velocity: final_velocity,
                        channel,
                    },
                });

                let remaining_q32 =
                    duration_samples_q32.saturating_add(i64::from(timing) << Q32_SHIFT);
                self.active_notes.push(PendingNote {
                    channel,
                    note: final_note,
                    remaining_samples: i64_q32_32_to_f64_soft_free(remaining_q32),
                    total_samples: i64_q32_32_to_f64_soft_free(duration_samples_q32),
                    port_index: ctx.track_idx,
                    target_bend: 0.0,
                    target_pressure: 0.0,
                    target_timbre: 0.0,
                });
            }
        } else {
            let base_timing_q32 =
                i64::from(ctx.frame_idx.min(u32::MAX as usize) as u32) << Q32_SHIFT;
            for note in &region.notes {
                let channel = self.next_mpe_channel;
                self.next_mpe_channel = if self.next_mpe_channel >= 15 {
                    1
                } else {
                    self.next_mpe_channel + 1
                };
                let duration_samples_q32 =
                    q32_mul_i64(f32_to_i64_q32_32_soft_free(note.duration), sps_q32);

                let final_note = Self::calculate_pitch_for_track(
                    ctx.data,
                    ctx.track_idx,
                    note.note,
                    note.note_index,
                    ctx.transpose,
                    ctx.active_harmony,
                );
                let final_velocity = (note.velocity * ctx.velocity_multiplier).clamp(0.0, 1.0);

                // Timing relative to region start
                let note_offset_q32 = q32_mul_i64(f32_to_i64_q32_32_soft_free(note.step), sps_q32);
                let timing_q32 = base_timing_q32.saturating_add(note_offset_q32);
                let timing = if timing_q32 <= 0 {
                    0
                } else {
                    q32_round_int(timing_q32).clamp(0, i64::from(u32::MAX)) as u32
                };

                if ctx.track_idx < ctx.per_track_events.len() {
                    ctx.per_track_events[ctx.track_idx].push(TimedMidiEvent {
                        timing,
                        event: MidiEvent::NoteOn {
                            note: final_note,
                            velocity: final_velocity,
                            channel,
                        },
                    });

                    let remaining_q32 =
                        duration_samples_q32.saturating_add(i64::from(timing) << Q32_SHIFT);
                    self.active_notes.push(PendingNote {
                        channel,
                        note: final_note,
                        remaining_samples: i64_q32_32_to_f64_soft_free(remaining_q32),
                        total_samples: i64_q32_32_to_f64_soft_free(duration_samples_q32),
                        port_index: ctx.track_idx,
                        target_bend: note.pitch_bend,
                        target_pressure: note.pressure,
                        target_timbre: note.timbre,
                    });
                }
            }
        }
    }

    pub(super) fn evaluate_condition(
        condition: crate::data_model::TrigCondition,
        cycle_count: u32,
        last_fired: bool,
        last_fired_prev: bool,
        fill_mode: bool,
        random_coin: f32,
    ) -> bool {
        use crate::data_model::TrigCondition;
        match condition {
            TrigCondition::Always => true,
            TrigCondition::Cycle(a, b) => {
                let b = u32::from(b).max(1);
                (cycle_count % b) == u32::from(a.saturating_sub(1))
            }
            TrigCondition::First => cycle_count == 0,
            TrigCondition::NotFirst => cycle_count > 0,
            TrigCondition::Pre => last_fired,
            TrigCondition::NotPre => !last_fired,
            TrigCondition::Fill => fill_mode,
            TrigCondition::NotFill => !fill_mode,
            TrigCondition::Neighbour => last_fired_prev,
            TrigCondition::NotNeighbour => !last_fired_prev,
            TrigCondition::Random => random_coin < 0.5,
        }
    }

    pub(super) fn calculate_pitch_for_track(
        data: &SequencerData,
        track_idx: usize,
        base_note: u8,
        note_index: usize,
        transpose: i8,
        active_harmony: Option<crate::data_model::sequencer::HarmonyMarker>,
    ) -> u8 {
        let melodic_follow = data
            .tracks
            .get(track_idx)
            .is_none_or(|t| t.melodic_scale_follow);
        if !melodic_follow {
            return base_note.min(127);
        }
        Self::calculate_pitch(data, base_note, note_index, transpose, active_harmony)
    }

    pub(super) fn calculate_pitch(
        data: &SequencerData,
        base_note: u8,
        note_index: usize,
        transpose: i8,
        active_harmony: Option<crate::data_model::sequencer::HarmonyMarker>,
    ) -> u8 {
        use crate::data_model::Scale;
        let scale = active_harmony.as_ref().map_or(data.scale, |m| m.scale);
        let root_note = active_harmony
            .as_ref()
            .map_or(data.root_note, |m| m.root_note);

        let note = if scale == Scale::Chromatic {
            base_note
        } else if note_index == 0 {
            scale.clamp_note(base_note, root_note % 12)
        } else {
            let root_midi = if root_note < 12 {
                60 + i32::from(root_note % 12)
            } else {
                i32::from(root_note)
            };
            let intervals = scale.intervals();
            let octaves = (note_index / intervals.len()).min(i32::MAX as usize) as i32;
            let degree = note_index % intervals.len();
            (root_midi + (octaves * 12) + i32::from(intervals[degree])).clamp(0, 127) as u8
        };

        (i32::from(note) + i32::from(transpose)).clamp(0, 127) as u8
    }

    #[inline]
    fn sort_track_midi_events_by_timing(track_events: &mut [TimedMidiEvent]) {
        for i in 1..track_events.len() {
            let key = track_events[i];
            let mut j = i;
            while j > 0 && track_events[j - 1].timing > key.timing {
                track_events[j] = track_events[j - 1];
                j -= 1;
            }
            track_events[j] = key;
        }
    }

    /// Promotes deferred per-track CV events falling inside the current block and defers newly
    /// scheduled CV events whose sample-accurate `timing >= frames_elapsed` (`0` RT allocs).
    pub fn update_deferred_cv_events(
        &mut self,
        frames_elapsed: usize,
        per_track_cv_events: &mut [Vec<TimedCvEvent>],
    ) {
        let frames_u32 = frames_elapsed.min(u32::MAX as usize) as u32;
        if frames_u32 == 0 {
            return;
        }
        self.deferred_cv_events.retain_mut(|deferred| {
            if deferred.event.timing < frames_u32 {
                if deferred.port_index < per_track_cv_events.len() {
                    per_track_cv_events[deferred.port_index].push(deferred.event);
                }
                false
            } else {
                deferred.event.timing -= frames_u32;
                true
            }
        });

        for (port_index, track_cv_events) in per_track_cv_events.iter_mut().enumerate() {
            let mut idx = 0;
            while idx < track_cv_events.len() {
                if track_cv_events[idx].timing >= frames_u32 {
                    let mut ev = track_cv_events.remove(idx);
                    ev.timing -= frames_u32;
                    self.deferred_cv_events.push(DeferredTrackCvEvent {
                        port_index,
                        event: ev,
                    });
                } else {
                    idx += 1;
                }
            }
            for i in 1..track_cv_events.len() {
                let key = track_cv_events[i];
                let mut j = i;
                while j > 0 && track_cv_events[j - 1].timing > key.timing {
                    track_cv_events[j] = track_cv_events[j - 1];
                    j -= 1;
                }
                track_cv_events[j] = key;
            }
        }
    }

    /// `update_active_notes` function.
    pub fn update_active_notes(
        &mut self,
        frames_elapsed: usize,
        per_track_events: &mut [Vec<TimedMidiEvent>],
    ) {
        let frames_u32 = frames_elapsed.min(u32::MAX as usize) as u32;
        let elapsed_q32 = i64::from(frames_u32) << Q32_SHIFT;

        if frames_u32 > 0 {
            self.deferred_events.retain_mut(|deferred| {
                if deferred.event.timing < frames_u32 {
                    if deferred.port_index < per_track_events.len() {
                        per_track_events[deferred.port_index].push(deferred.event);
                    }
                    false
                } else {
                    deferred.event.timing -= frames_u32;
                    true
                }
            });

            for (port_index, track_events) in per_track_events.iter_mut().enumerate() {
                let mut idx = 0;
                while idx < track_events.len() {
                    if track_events[idx].timing >= frames_u32 {
                        let mut ev = track_events.remove(idx);
                        ev.timing -= frames_u32;
                        self.deferred_events.push(DeferredTrackMidiEvent {
                            port_index,
                            event: ev,
                        });
                    } else {
                        idx += 1;
                    }
                }
                // Stably insertion-sort newly promoted deferred events by sample timing (`0` stack blowup).
                Self::sort_track_midi_events_by_timing(track_events);
            }
        }

        let mut appended_ramp_events = false;
        self.active_notes.retain_mut(|note| {
            if f64_is_nan_soft_free(note.remaining_samples) {
                if note.port_index < per_track_events.len() {
                    Self::insert_expiring_note_off(
                        &mut per_track_events[note.port_index],
                        TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOff {
                                channel: note.channel,
                                note: note.note,
                                velocity: 0.0,
                            },
                        },
                        false,
                    );
                }
                return false;
            }

            let prev_rem_q32 = f64_to_i64_q32_32_soft_free(note.remaining_samples);
            let new_rem_q32 = prev_rem_q32.saturating_sub(elapsed_q32);
            note.remaining_samples = i64_q32_32_to_f64_soft_free(new_rem_q32);

            let total_q32 = f64_to_i64_q32_32_soft_free(note.total_samples);
            if new_rem_q32 > 0
                && new_rem_q32 <= total_q32
                && note.port_index < per_track_events.len()
                && (fast_absf(note.target_bend) > 0.0
                    || fast_absf(note.target_pressure) > 0.0
                    || fast_absf(note.target_timbre) > 0.0)
            {
                let onset_timing = if prev_rem_q32 > total_q32 && frames_u32 > 0 {
                    q32_round_int(prev_rem_q32.saturating_sub(total_q32))
                        .clamp(0, i64::from(frames_u32 - 1)) as u32
                } else {
                    0
                };
                let rem_f32 = i64_q32_32_to_f32_soft_free(new_rem_q32);
                let total_f32 =
                    f64_to_f32_soft_free(note.total_samples).max(MIN_PROGRESS_DENOM_SAMPLES);
                let progress_f32 = 1.0 - (rem_f32 / total_f32).clamp(0.0, 1.0);

                let current_bend = note.target_bend * progress_f32;
                let current_pressure = note.target_pressure * progress_f32;
                let current_timbre = note.target_timbre * progress_f32;

                per_track_events[note.port_index].push(TimedMidiEvent {
                    timing: onset_timing,
                    event: MidiEvent::PitchBend {
                        channel: note.channel,
                        value: current_bend,
                    },
                });
                per_track_events[note.port_index].push(TimedMidiEvent {
                    timing: onset_timing,
                    event: MidiEvent::ChannelPressure {
                        channel: note.channel,
                        pressure: current_pressure,
                    },
                });
                per_track_events[note.port_index].push(TimedMidiEvent {
                    timing: onset_timing,
                    event: MidiEvent::ControlChange {
                        channel: note.channel,
                        controller: 74,
                        value: current_timbre,
                    },
                });
                appended_ramp_events = true;
            }

            if new_rem_q32 <= 0 {
                if note.port_index < per_track_events.len() {
                    let max_frame = frames_u32.saturating_sub(1);
                    let timing = if prev_rem_q32 <= 0 {
                        0
                    } else {
                        (q32_round_int(prev_rem_q32).clamp(0, i64::from(u32::MAX)) as u32)
                            .min(max_frame)
                    };
                    let is_zero_dur = total_q32 <= 0;
                    Self::insert_expiring_note_off(
                        &mut per_track_events[note.port_index],
                        TimedMidiEvent {
                            timing,
                            event: MidiEvent::NoteOff {
                                channel: note.channel,
                                note: note.note,
                                velocity: 0.0,
                            },
                        },
                        is_zero_dur,
                    );
                }
                false
            } else {
                true
            }
        });

        // Update active slides (deferring emission until `new_rem_q32 <= total_q32` when swung/nudged).
        self.active_slides.retain_mut(|slide| {
            let prev_rem_q32 = f64_to_i64_q32_32_soft_free(slide.remaining_samples);
            let new_rem_q32 = prev_rem_q32.saturating_sub(elapsed_q32);
            slide.remaining_samples = i64_q32_32_to_f64_soft_free(new_rem_q32);

            let total_q32 = f64_to_i64_q32_32_soft_free(slide.total_samples);
            if new_rem_q32 <= total_q32 && slide.port_index < per_track_events.len() {
                let onset_timing = if prev_rem_q32 > total_q32 && frames_u32 > 0 {
                    q32_round_int(prev_rem_q32.saturating_sub(total_q32))
                        .clamp(0, i64::from(frames_u32 - 1)) as u32
                } else {
                    0
                };
                let rem_f32 = i64_q32_32_to_f32_soft_free(new_rem_q32);
                let total_f32 =
                    f64_to_f32_soft_free(slide.total_samples).max(MIN_PROGRESS_DENOM_SAMPLES);
                let progress_f32 = 1.0 - (rem_f32 / total_f32).clamp(0.0, 1.0);
                let current_value =
                    slide.start_value + (slide.target_value - slide.start_value) * progress_f32;

                per_track_events[slide.port_index].push(TimedMidiEvent {
                    timing: onset_timing,
                    event: MidiEvent::ControlChange {
                        channel: slide.channel,
                        controller: slide.controller,
                        value: current_value,
                    },
                });
                appended_ramp_events = true;
            }

            new_rem_q32 > 0
        });

        if appended_ramp_events {
            for track_events in per_track_events.iter_mut() {
                Self::sort_track_midi_events_by_timing(track_events);
            }
        }
    }

    /// Inserts an expiring `NoteOff` at its chronological position BEFORE any same-sample
    /// `ProgramChange` / `CC` / `NoteOn` trigger (except for zero-duration notes whose
    /// `NoteOn` was just fired on the exact same sample and `(channel, note)`).
    fn insert_expiring_note_off(
        track_events: &mut Vec<TimedMidiEvent>,
        ev: TimedMidiEvent,
        after_same_note_on: bool,
    ) {
        let timing = ev.timing;
        let insert_idx = if after_same_note_on {
            track_events
                .iter()
                .position(|existing| existing.timing > timing)
                .unwrap_or(track_events.len())
        } else {
            track_events
                .iter()
                .position(|existing| {
                    existing.timing > timing
                        || (existing.timing == timing
                            && !matches!(existing.event, MidiEvent::NoteOff { .. }))
                })
                .unwrap_or(track_events.len())
        };
        track_events.insert(insert_idx, ev);
    }

    /// Rescales pending `deferred_events`, `active_notes`, and `active_slides` sample counts
    /// proportionally across a live tempo or sample-rate change (`0` soft-float).
    pub(crate) fn rescale_timings_q64(&mut self, old_sps_q64: i128, new_sps_q64: i128) {
        let old_q32 = old_sps_q64 >> Q32_SHIFT;
        let new_q32 = new_sps_q64 >> Q32_SHIFT;
        if old_q32 <= 0 || new_q32 <= 0 || old_q32 == new_q32 {
            return;
        }
        let half_old = old_q32 >> 1;
        for deferred in &mut self.deferred_events {
            let scaled = (i128::from(deferred.event.timing)
                .saturating_mul(new_q32)
                .saturating_add(half_old))
                / old_q32;
            deferred.event.timing = scaled.clamp(0, i128::from(u32::MAX)) as u32;
        }
        for deferred in &mut self.deferred_cv_events {
            let scaled = (i128::from(deferred.event.timing)
                .saturating_mul(new_q32)
                .saturating_add(half_old))
                / old_q32;
            deferred.event.timing = scaled.clamp(0, i128::from(u32::MAX)) as u32;
        }
        for note in &mut self.active_notes {
            if !f64_is_nan_soft_free(note.remaining_samples) {
                let rem_q32 = i128::from(f64_to_i64_q32_32_soft_free(note.remaining_samples));
                let scaled_rem = rem_q32.saturating_mul(new_q32) / old_q32;
                note.remaining_samples = i64_q32_32_to_f64_soft_free(
                    scaled_rem.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64,
                );
            }
            if !f64_is_nan_soft_free(note.total_samples) {
                let tot_q32 = i128::from(f64_to_i64_q32_32_soft_free(note.total_samples));
                let scaled_tot = tot_q32.saturating_mul(new_q32) / old_q32;
                note.total_samples = i64_q32_32_to_f64_soft_free(
                    scaled_tot.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64,
                );
            }
        }
        for slide in &mut self.active_slides {
            let rem_q32 = i128::from(f64_to_i64_q32_32_soft_free(slide.remaining_samples));
            let scaled_rem = rem_q32.saturating_mul(new_q32) / old_q32;
            slide.remaining_samples = i64_q32_32_to_f64_soft_free(
                scaled_rem.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64,
            );
            let tot_q32 = i128::from(f64_to_i64_q32_32_soft_free(slide.total_samples));
            let scaled_tot = tot_q32.saturating_mul(new_q32) / old_q32;
            slide.total_samples = i64_q32_32_to_f64_soft_free(
                scaled_tot.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64,
            );
        }
    }

    /// Immediately flushes all sustaining `active_notes` and pending `deferred_events` for
    /// a single stopped track (`CLIP_STOPPED_CV`), emitting `NoteOff` at `timing`.
    pub fn flush_active_notes_for_track(
        &mut self,
        track_idx: usize,
        timing: u32,
        per_track_events: &mut [Vec<TimedMidiEvent>],
    ) {
        self.active_notes.retain(|note| {
            if note.port_index == track_idx {
                if track_idx < per_track_events.len() {
                    Self::insert_expiring_note_off(
                        &mut per_track_events[track_idx],
                        TimedMidiEvent {
                            timing,
                            event: MidiEvent::NoteOff {
                                channel: note.channel,
                                note: note.note,
                                velocity: 0.0,
                            },
                        },
                        false,
                    );
                }
                false
            } else {
                true
            }
        });
        self.deferred_events
            .retain(|deferred| deferred.port_index != track_idx);
        self.deferred_cv_events
            .retain(|deferred| deferred.port_index != track_idx);
        self.active_slides
            .retain(|slide| slide.port_index != track_idx);
    }

    /// `flush_active_notes(&mut` function.
    pub fn flush_active_notes(&mut self, per_track_events: &mut [Vec<TimedMidiEvent>]) {
        for note in &self.active_notes {
            if note.port_index < per_track_events.len() {
                per_track_events[note.port_index].push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel: note.channel,
                        note: note.note,
                        velocity: 0.0,
                    },
                });
            }
        }
        self.active_notes.clear();
        self.active_slides.clear();
        self.deferred_events.clear();
        self.deferred_cv_events.clear();
    }

    pub(super) fn is_track_audible(data: &SequencerData, track_idx: usize) -> bool {
        let any_solo = data.tracks.iter().any(|t| t.soloed);
        if any_solo {
            data.tracks.get(track_idx).is_some_and(|t| t.soloed)
        } else {
            !data.tracks.get(track_idx).is_some_and(|t| t.muted)
        }
    }
}
