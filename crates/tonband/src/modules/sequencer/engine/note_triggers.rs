use fast_rands::{Rand, StdRand};

use super::{
    ActiveSlide, FiredStepNote, NoteParams, PendingNote, SequencerEngine, StepActions,
    TriggerContext,
};
use crate::{
    data_model::{SequencerData, sequencer::pattern::VelocityRamp},
    events::{MidiEvent, TimedCvEvent, TimedMidiEvent},
    fast_math::{
        FastMathExt, Q32_SHIFT, f32_to_i64_q32_32_soft_free, f64_to_i64_q32_32_soft_free,
        i64_q32_32_to_f64_soft_free, q32_mul_i64, q32_round_int,
    },
};

const HUMANIZE_STEP_SCALE_F32: f32 = 0.33;
const DEFAULT_PATTERN_STEPS: usize = 16;
const SLIDE_ACTIVE_THRESHOLD: f32 = 0.001;

#[derive(Debug, Clone, Copy)]
pub(super) struct StepTimingContextQ32 {
    pub(super) step: usize,
    pub(super) sps_q32: i64,
    pub(super) pattern_len_q32: i64,
    pub(super) combined_groove: f32,
    pub(super) swing_samples_q32: i64,
    pub(super) max_human_q32: i64,
    pub(super) base_timing_q32: i64,
}

#[derive(Debug, Clone, Copy)]
struct TimingOffsetParamsQ32 {
    retrigger_rate: f32,
    r_idx: u8,
    arp_idx: usize,
    note_count: usize,
    samples_per_sub_step_q32: i64,
    nudge_samples_q32: i64,
    swing_samples_q32: i64,
    human_samples_q32: i64,
    samples_per_step_q32: i64,
}

#[derive(Debug, Clone, Copy)]
struct NoteTriggerParamsQ32 {
    note_idx: usize,
    final_note: u8,
    final_velocity: f32,
    timing: u32,
    duration_samples_q32: i64,
}

impl SequencerEngine {
    /// Generates Euclidean rhythm notes if the track has Euclidean parameters configured
    /// and the active pattern carries no explicit notes.
    pub(super) fn generate_euclidean_notes(
        rng: &mut StdRand,
        notes: &mut alloc::vec::Vec<crate::data_model::NoteEvent>,
        track_idx: usize,
        pattern_index: usize,
        step: usize,
        data: &SequencerData,
    ) {
        let Some(track) = data.tracks.get(track_idx) else {
            return;
        };
        let active_pat = Self::resolve_playback_pattern(track, pattern_index, data.fill_mode);
        if active_pat.is_some_and(|p| !p.active_notes().is_empty()) {
            return;
        }

        let e_steps = track.euclidean.steps;
        let e_hits = track.euclidean.hits;
        let e_offset = track.euclidean.offset;
        let e_prob = track.euclidean.probability;

        if e_hits > 0 && e_steps > 0 {
            let step_in_cycle = (step as i32 + i32::from(e_offset)).rem_euclid(i32::from(e_steps));
            let current_hit =
                ((step_in_cycle as f32 * f32::from(e_hits)) / f32::from(e_steps)).fast_floor();
            let prev_hit = (((step_in_cycle - 1) as f32 * f32::from(e_hits)) / f32::from(e_steps))
                .fast_floor();

            if current_hit > prev_hit {
                let r_u16 = (rng.next() % 1000) as u16;
                let r = f32::from(r_u16) / 1000.0;
                if r < e_prob && notes.is_empty() {
                    notes.push(crate::data_model::NoteEvent {
                        step: step as f32,
                        trigger: true,
                        velocity: 1.0,
                        note: {
                            let base = track_idx.min(127) as u8;
                            36u8.saturating_add(base).min(127)
                        },
                        ..Default::default()
                    });
                }
            }
        }
    }

    /// Allocation-free, `O(1)`-stack stable in-place insertion sort for per-step note arrays.
    ///
    /// Avoids `core::slice::sort::stable::driftsort_main`'s `~4.1 KiB` stack scratch buffer on
    /// Cortex-M33 while preserving exact tie-order stability.
    #[inline]
    fn insertion_sort_notes_by_key<K: Ord, F: FnMut(&crate::data_model::NoteEvent) -> K>(
        notes: &mut [crate::data_model::NoteEvent],
        mut key: F,
    ) {
        for i in 1..notes.len() {
            let mut j = i;
            while j > 0 && key(&notes[j]) < key(&notes[j - 1]) {
                notes.swap(j - 1, j);
                j -= 1;
            }
        }
    }

    /// Sorts notes according to the active arp mode. Only applies when there
    /// are multiple notes and arp mode is not Off.
    pub(super) fn sort_arp_notes(
        rng: &mut StdRand,
        notes: &mut [crate::data_model::NoteEvent],
        arp_mode: crate::data_model::ArpMode,
    ) {
        if arp_mode == crate::data_model::ArpMode::Off || notes.len() <= 1 {
            return;
        }
        match arp_mode {
            crate::data_model::ArpMode::Up => {
                Self::insertion_sort_notes_by_key(notes, |n| n.note);
            }
            crate::data_model::ArpMode::Down => {
                Self::insertion_sort_notes_by_key(notes, |n| core::cmp::Reverse(n.note));
            }
            crate::data_model::ArpMode::Random => {
                // Simple Fisher-Yates shuffle
                for i in (1..notes.len()).rev() {
                    let r = (rng.next() as usize) % (i + 1);
                    notes.swap(i, r);
                }
            }
            crate::data_model::ArpMode::Off => {} // Should not be reached
        }
    }

    /// Calculates the velocity for a ratchet sub-trigger based on the velocity ramp mode.
    pub(super) fn calculate_ratchet_velocity(
        rng: &mut StdRand,
        base_velocity: f32,
        ratchet: u8,
        r_idx: u8,
        velocity_ramp: VelocityRamp,
    ) -> f32 {
        if ratchet <= 1 {
            return base_velocity;
        }
        match velocity_ramp {
            VelocityRamp::Rising => base_velocity * ((f32::from(r_idx) + 1.0) / f32::from(ratchet)),
            VelocityRamp::Falling => {
                base_velocity * ((f32::from(ratchet) - f32::from(r_idx)) / f32::from(ratchet))
            }
            VelocityRamp::Random => {
                base_velocity * (f32::from((rng.next() % 1000) as u16) / 1000.0)
            }
            VelocityRamp::Flat => base_velocity,
        }
    }

    /// Resolves `(combined_groove, swing_samples_q32)` for the current track step (`0` soft-float).
    #[inline]
    fn compute_step_groove_and_swing_q32(ctx: &TriggerContext<'_>, sps_q32: i64) -> (f32, i64) {
        use crate::constants::SWING_FACTOR;

        let track_opt = ctx.data.tracks.get(ctx.track_idx);
        let active_pat = track_opt
            .and_then(|t| Self::resolve_playback_pattern(t, ctx.pattern_index, ctx.data.fill_mode));
        let track_level_swing = track_opt.and_then(|t| t.swing);
        let pattern_swing_override = active_pat.and_then(|p| p.swing_override);
        let effective_swing = track_level_swing.unwrap_or_else(|| {
            pattern_swing_override.unwrap_or(if ctx.swing > 0.0 {
                ctx.swing
            } else {
                ctx.data.groove_amount
            })
        });
        let combined_groove = effective_swing.clamp(0.0, 1.0);
        let swing_samples_q32 = if (ctx.step % 2) == 1 {
            let mpc_curve_groove =
                crate::modules::sequencer::clock::SequencerClock::mpc_swing_curve(combined_groove);
            let swing_ratio_q32 =
                f32_to_i64_q32_32_soft_free(mpc_curve_groove * (SWING_FACTOR as f32));
            q32_mul_i64(swing_ratio_q32, sps_q32)
        } else {
            0
        };
        (combined_groove, swing_samples_q32)
    }

    /// Precomputes step-invariant Q31.32 timing parameters for all notes on `ctx.step`.
    #[inline]
    pub(super) fn compute_step_timing_context_q32(
        ctx: &TriggerContext<'_>,
    ) -> StepTimingContextQ32 {
        let sps_q32 = f64_to_i64_q32_32_soft_free(ctx.samples_per_step);
        let track_opt = ctx.data.tracks.get(ctx.track_idx);
        let active_pat = track_opt
            .and_then(|t| Self::resolve_playback_pattern(t, ctx.pattern_index, ctx.data.fill_mode));
        let pat_len_steps = active_pat
            .map_or(DEFAULT_PATTERN_STEPS, |p| {
                if p.length == 0 {
                    DEFAULT_PATTERN_STEPS
                } else {
                    p.length
                }
            })
            .max(1);
        let pattern_len_q32 = sps_q32.saturating_mul(pat_len_steps as i64);
        let (combined_groove, swing_samples_q32) =
            Self::compute_step_groove_and_swing_q32(ctx, sps_q32);
        let max_human_q32 = q32_mul_i64(
            sps_q32,
            f32_to_i64_q32_32_soft_free(HUMANIZE_STEP_SCALE_F32),
        );
        let base_timing_q32 = i64::from(ctx.frame_idx.min(u32::MAX as usize) as u32) << Q32_SHIFT;
        StepTimingContextQ32 {
            step: ctx.step,
            sps_q32,
            pattern_len_q32,
            combined_groove,
            swing_samples_q32,
            max_human_q32,
            base_timing_q32,
        }
    }

    /// Resolves sample-accurate `timing` (`u32`) for a ratchet/arp substep, wrapping negative step-0 offsets.
    #[inline]
    fn resolve_substep_timing_u32(
        base_timing_q32: i64,
        pattern_len_q32: i64,
        wrap_negative_to_pattern_end: bool,
        offset_params: &TimingOffsetParamsQ32,
    ) -> u32 {
        let trigger_offset_q32 = Self::calculate_trigger_offset_q32(offset_params);
        let raw_timing_q32 = base_timing_q32.saturating_add(trigger_offset_q32);
        let timing_q32 = if raw_timing_q32 < 0 {
            if wrap_negative_to_pattern_end && pattern_len_q32 > 0 {
                raw_timing_q32.rem_euclid(pattern_len_q32)
            } else {
                0
            }
        } else {
            raw_timing_q32
        };
        if timing_q32 <= 0 {
            0
        } else {
            q32_round_int(timing_q32).clamp(0, i64::from(u32::MAX)) as u32
        }
    }

    /// Computes the initial (`r_idx == 0`) onset sample timing for `self.scratch_notes[note_idx]`.
    #[inline]
    pub(super) fn compute_note_onset_timing_u32(
        &self,
        note_idx: usize,
        note_count: usize,
        human_samples_q32: i64,
        step_timing: &StepTimingContextQ32,
    ) -> u32 {
        let ratchet = self.scratch_notes[note_idx].ratchet.max(1);
        let nudge = self.scratch_notes[note_idx].nudge;
        let retrigger_rate = self.scratch_notes[note_idx].retrigger_rate;
        let total_subdivisions =
            (u32::from(ratchet) * (note_count.min(u32::MAX as usize) as u32)).max(1);
        let samples_per_sub_step_q32 = step_timing.sps_q32 / i64::from(total_subdivisions);
        let nudge_samples_q32 =
            crate::modules::sequencer::clock::SequencerClock::resolve_micro_timing_offset_q32(
                nudge,
                step_timing.sps_q32,
            );
        Self::resolve_substep_timing_u32(
            step_timing.base_timing_q32,
            step_timing.pattern_len_q32,
            step_timing.step == 0,
            &TimingOffsetParamsQ32 {
                retrigger_rate,
                r_idx: 0,
                arp_idx: note_idx,
                note_count,
                samples_per_sub_step_q32,
                nudge_samples_q32,
                swing_samples_q32: step_timing.swing_samples_q32,
                human_samples_q32,
                samples_per_step_q32: step_timing.sps_q32,
            },
        )
    }

    /// Emits note triggers for all ratchet subdivisions of a single firing note event.
    pub(super) fn emit_note_with_ratchets(
        &mut self,
        params: &NoteParams,
        fired: FiredStepNote,
        is_first_fired_on_step: bool,
        step_timing: &StepTimingContextQ32,
        ctx: &mut TriggerContext<'_>,
        actions: &mut StepActions,
    ) {
        let NoteParams {
            note_idx,
            note_pitch,
            note_index,
            velocity,
            duration,
            nudge,
            ratchet,
            note_count,
        } = *params;

        let total_subdivisions =
            (u32::from(ratchet) * (note_count.min(u32::MAX as usize) as u32)).max(1);
        let sps_q32 = step_timing.sps_q32;
        let effective_step_q32 = if (ctx.step & 1) == 1 && step_timing.swing_samples_q32 > 0 {
            sps_q32.saturating_sub(step_timing.swing_samples_q32).max(1)
        } else {
            sps_q32
        };
        let samples_per_sub_step_q32 = effective_step_q32 / i64::from(total_subdivisions);
        let duration_q32 = f32_to_i64_q32_32_soft_free(duration);
        let duration_samples_q32 =
            q32_mul_i64(duration_q32, sps_q32) / i64::from(total_subdivisions);
        let nudge_samples_q32 =
            crate::modules::sequencer::clock::SequencerClock::resolve_micro_timing_offset_q32(
                nudge, sps_q32,
            );

        let final_note = Self::calculate_pitch_for_track(
            ctx.data,
            ctx.track_idx,
            note_pitch,
            note_index,
            ctx.transpose,
            ctx.active_harmony,
        );
        let mpc_vel = crate::modules::sequencer::clock::SequencerClock::mpc_velocity_accent(
            velocity,
            step_timing.combined_groove,
            ctx.step,
        );
        let human_vel = crate::modules::sequencer::clock::SequencerClock::organic_velocity_jitter(
            &mut self.rng,
            mpc_vel,
            ctx.humanize,
        );
        let base_velocity = (human_vel * ctx.velocity_multiplier).clamp(0.0, 1.0);
        let arp_idx = note_idx;

        for r_idx in 0..ratchet {
            let velocity_ramp = self.scratch_notes[note_idx].velocity_ramp;
            let retrigger_rate = self.scratch_notes[note_idx].retrigger_rate;
            if r_idx > 0
                && retrigger_rate > 0.0
                && (f32::from(r_idx) * retrigger_rate) >= duration.max(1.0)
            {
                break;
            }
            let cv1 = self.scratch_notes[note_idx].cv1;
            let cv2 = self.scratch_notes[note_idx].cv2;
            let trigger = self.scratch_notes[note_idx].trigger;

            let final_velocity = Self::calculate_ratchet_velocity(
                &mut self.rng,
                base_velocity,
                ratchet,
                r_idx,
                velocity_ramp,
            );

            let timing = if r_idx == 0 {
                fired.onset_timing
            } else {
                Self::resolve_substep_timing_u32(
                    step_timing.base_timing_q32,
                    step_timing.pattern_len_q32,
                    step_timing.step == 0,
                    &TimingOffsetParamsQ32 {
                        retrigger_rate,
                        r_idx,
                        arp_idx,
                        note_count,
                        samples_per_sub_step_q32,
                        nudge_samples_q32,
                        swing_samples_q32: step_timing.swing_samples_q32,
                        human_samples_q32: fired.human_samples_q32,
                        samples_per_step_q32: sps_q32,
                    },
                )
            };

            if r_idx == 0 && is_first_fired_on_step && ctx.track_idx < ctx.per_track_cv_events.len()
            {
                ctx.per_track_cv_events[ctx.track_idx].push(TimedCvEvent { timing, cv1, cv2 });
            }

            if r_idx == 0
                && is_first_fired_on_step
                && !trigger
                && ctx.track_idx < ctx.per_track_events.len()
            {
                let channel = Self::MPE_MASTER_CHANNEL;
                let has_slide = self.scratch_notes[note_idx]
                    .parameter_locks
                    .iter()
                    .any(|(name, val)| name == "slide" && *val > SLIDE_ACTIVE_THRESHOLD);
                self.emit_parameter_locks(note_idx, channel, timing, has_slide, ctx);
            }

            if trigger && ctx.track_idx < ctx.per_track_events.len() {
                self.emit_note_trigger(
                    &NoteTriggerParamsQ32 {
                        note_idx,
                        final_note,
                        final_velocity,
                        timing,
                        duration_samples_q32,
                    },
                    ctx,
                    actions,
                );
            }
        }
    }

    /// Calculates the trigger offset in Q31.32 samples for a given ratchet/arp sub-step (`0` soft-float).
    fn calculate_trigger_offset_q32(params: &TimingOffsetParamsQ32) -> i64 {
        let TimingOffsetParamsQ32 {
            retrigger_rate,
            r_idx,
            arp_idx,
            note_count,
            samples_per_sub_step_q32,
            nudge_samples_q32,
            swing_samples_q32,
            human_samples_q32,
            samples_per_step_q32,
        } = *params;
        let arp_offset_idx = if note_count > 1 {
            u32::from(r_idx) * (note_count.min(u32::MAX as usize) as u32)
                + (arp_idx.min(u32::MAX as usize) as u32)
        } else {
            u32::from(r_idx)
        };

        let base_q32 = if retrigger_rate > 0.0 {
            let rate_q32 = f32_to_i64_q32_32_soft_free(arp_offset_idx as f32 * retrigger_rate);
            q32_mul_i64(rate_q32, samples_per_step_q32)
        } else {
            i64::from(arp_offset_idx).saturating_mul(samples_per_sub_step_q32)
        };
        base_q32
            .saturating_add(nudge_samples_q32)
            .saturating_add(swing_samples_q32)
            .saturating_add(human_samples_q32)
    }

    /// Emits a single note trigger: processes action probability, assigns MPE channel,
    /// sends parameter locks as MIDI CC (with optional slide), and pushes `NoteOn` + `PendingNote`.
    fn emit_note_trigger(
        &mut self,
        params: &NoteTriggerParamsQ32,
        ctx: &mut TriggerContext<'_>,
        actions: &mut StepActions,
    ) {
        let NoteTriggerParamsQ32 {
            note_idx,
            final_note,
            final_velocity,
            timing,
            duration_samples_q32,
        } = *params;
        let action_r = f32::from((self.rng.next() % 1000) as u16) / 1000.0;
        let action_probability = self.scratch_notes[note_idx].action_probability;
        let reverse_playback = self.scratch_notes[note_idx].reverse_playback;
        let jump_target = self.scratch_notes[note_idx].jump_target;
        let pitch_bend = self.scratch_notes[note_idx].pitch_bend;
        let pressure = self.scratch_notes[note_idx].pressure;
        let timbre = self.scratch_notes[note_idx].timbre;

        if action_r <= action_probability {
            if reverse_playback {
                actions.reverse_playback = true;
            }
            if let Some(j) = jump_target {
                actions.jump_target = Some(j);
            }
        }

        let channel = self.next_mpe_channel.clamp(
            Self::MPE_FIRST_MEMBER_CHANNEL,
            Self::MPE_LAST_MEMBER_CHANNEL,
        );
        self.next_mpe_channel = if channel >= Self::MPE_LAST_MEMBER_CHANNEL {
            Self::MPE_FIRST_MEMBER_CHANNEL
        } else {
            channel + 1
        };

        let has_slide = self.scratch_notes[note_idx]
            .parameter_locks
            .iter()
            .any(|(name, val)| name == "slide" && *val > SLIDE_ACTIVE_THRESHOLD);

        // Emit pre-NoteOn locks (CC 103 sample_start and ProgramChange) before NoteOn
        // so SamplerNode::trigger_voice consumes next_offset at NoteOn time.
        self.emit_pre_note_parameter_locks(note_idx, channel, timing, ctx);

        ctx.per_track_events[ctx.track_idx].push(TimedMidiEvent {
            timing,
            event: MidiEvent::NoteOn {
                note: final_note,
                velocity: final_velocity,
                channel,
            },
        });

        // Emit Parameter Locks as MIDI CC after NoteOn so voice-targeted MPE CCs
        // (e.g. CC 74 cutoff, CC 71 resonance) find the newly allocated voice on `channel`.
        self.emit_parameter_locks(note_idx, channel, timing, has_slide, ctx);

        let remaining_q32 = duration_samples_q32.saturating_add(i64::from(timing) << Q32_SHIFT);
        self.active_notes.push(PendingNote {
            channel,
            note: final_note,
            remaining_samples: i64_q32_32_to_f64_soft_free(remaining_q32),
            total_samples: i64_q32_32_to_f64_soft_free(duration_samples_q32),
            port_index: ctx.track_idx,
            target_bend: pitch_bend,
            target_pressure: pressure,
            target_timbre: timbre,
        });
    }

    /// Emits portamento switch (`CC 65`) and time (`CC 5`) CCs when slide is active,
    /// or resets both to `0.0` when a non-slide step follows a slide step on the same track.
    fn sync_slide_cc_locks(
        &mut self,
        channel: u8,
        timing: u32,
        slide_val: Option<f32>,
        ctx: &mut TriggerContext<'_>,
    ) {
        let sw_idx = usize::from(Self::CC_PORTAMENTO_SWITCH);
        let time_idx = usize::from(Self::CC_PORTAMENTO_TIME);
        if let Some(val) = slide_val.filter(|&v| v > 0.001) {
            if let Some(track_ccs) = self.track_last_cc_values.get_mut(ctx.track_idx) {
                if sw_idx < track_ccs.len() {
                    track_ccs[sw_idx] = 1.0;
                }
                if time_idx < track_ccs.len() {
                    track_ccs[time_idx] = val;
                }
            }
            ctx.per_track_events[ctx.track_idx].push(TimedMidiEvent {
                timing,
                event: MidiEvent::ControlChange {
                    channel,
                    controller: Self::CC_PORTAMENTO_SWITCH,
                    value: 1.0,
                },
            });
            ctx.per_track_events[ctx.track_idx].push(TimedMidiEvent {
                timing,
                event: MidiEvent::ControlChange {
                    channel,
                    controller: Self::CC_PORTAMENTO_TIME,
                    value: val,
                },
            });
        } else if let Some(track_ccs) = self.track_last_cc_values.get_mut(ctx.track_idx) {
            let was_enabled = track_ccs.get(sw_idx).copied().unwrap_or(0.0) > 0.0
                || track_ccs.get(time_idx).copied().unwrap_or(0.0) > 0.0;
            if was_enabled {
                if sw_idx < track_ccs.len() {
                    track_ccs[sw_idx] = 0.0;
                }
                if time_idx < track_ccs.len() {
                    track_ccs[time_idx] = 0.0;
                }
                ctx.per_track_events[ctx.track_idx].push(TimedMidiEvent {
                    timing,
                    event: MidiEvent::ControlChange {
                        channel,
                        controller: Self::CC_PORTAMENTO_SWITCH,
                        value: 0.0,
                    },
                });
                ctx.per_track_events[ctx.track_idx].push(TimedMidiEvent {
                    timing,
                    event: MidiEvent::ControlChange {
                        channel,
                        controller: Self::CC_PORTAMENTO_TIME,
                        value: 0.0,
                    },
                });
            }
        }
    }

    #[inline]
    fn set_track_cc_lock_bit(mask: &mut [u64; 2], cc: u8) {
        let idx = usize::from(cc >> 6);
        let bit = u32::from(cc & 63);
        if idx < 2 {
            mask[idx] |= 1u64 << bit;
        }
    }

    #[inline]
    fn clear_track_cc_lock_bit(mask: &mut [u64; 2], cc: u8) {
        let idx = usize::from(cc >> 6);
        let bit = u32::from(cc & 63);
        if idx < 2 {
            mask[idx] &= !(1u64 << bit);
        }
    }

    #[inline]
    const fn has_track_cc_lock_bit(mask: [u64; 2], cc: u8) -> bool {
        let idx = (cc >> 6) as usize;
        let bit = (cc & 63) as u32;
        idx < 2 && (mask[idx] & (1u64 << bit)) != 0
    }

    /// Emits pre-NoteOn parameter locks (`CC_SAMPLE_START_OFFSET` and `ProgramChange`)
    /// that must arrive before `NoteOn` triggers the voice, and clears a previously locked
    /// `CC_SAMPLE_START_OFFSET` when an unlocked step follows.
    fn emit_pre_note_parameter_locks(
        &mut self,
        note_idx: usize,
        channel: u8,
        timing: u32,
        ctx: &mut TriggerContext<'_>,
    ) {
        let mut has_sample_start_lock = false;
        let lock_count = self.scratch_notes[note_idx].parameter_locks.len();
        for lock_idx in 0..lock_count {
            let (ref name, val) = self.scratch_notes[note_idx].parameter_locks[lock_idx];
            if name == "preset" || name == "sound" {
                let program = Self::resolve_program_change_value(val);
                ctx.per_track_events[ctx.track_idx].push(TimedMidiEvent {
                    timing,
                    event: MidiEvent::ProgramChange { channel, program },
                });
                continue;
            }
            let cc = Self::map_param_name_to_cc(name);
            if cc == Self::CC_SAMPLE_START_OFFSET {
                has_sample_start_lock = true;
                ctx.per_track_events[ctx.track_idx].push(TimedMidiEvent {
                    timing,
                    event: MidiEvent::ControlChange {
                        channel,
                        controller: cc,
                        value: val,
                    },
                });
                if let Some(slot) = self
                    .track_last_cc_values
                    .get_mut(ctx.track_idx)
                    .and_then(|track_ccs| track_ccs.get_mut(usize::from(cc)))
                {
                    *slot = val;
                }
                if let Some(mask) = self.scratch.track_locked_cc_masks.get_mut(ctx.track_idx) {
                    Self::set_track_cc_lock_bit(mask, cc);
                }
            }
        }
        if !has_sample_start_lock
            && let Some(mask) = self.scratch.track_locked_cc_masks.get_mut(ctx.track_idx)
            && Self::has_track_cc_lock_bit(*mask, Self::CC_SAMPLE_START_OFFSET)
        {
            Self::clear_track_cc_lock_bit(mask, Self::CC_SAMPLE_START_OFFSET);
            let restore_val = Self::default_unlocked_cc_value(Self::CC_SAMPLE_START_OFFSET);
            ctx.per_track_events[ctx.track_idx].push(TimedMidiEvent {
                timing,
                event: MidiEvent::ControlChange {
                    channel,
                    controller: Self::CC_SAMPLE_START_OFFSET,
                    value: restore_val,
                },
            });
            if let Some(slot) = self
                .track_last_cc_values
                .get_mut(ctx.track_idx)
                .and_then(|track_ccs| track_ccs.get_mut(usize::from(Self::CC_SAMPLE_START_OFFSET)))
            {
                *slot = restore_val;
            }
        }
    }

    /// Computes the union of post-`NoteOn` parameter-lock CCs across the subset of notes on the
    /// current step that actually fire, and restores any previously locked track CCs (and slide
    /// state) once on `MPE_MASTER_CHANNEL` at `min_onset_timing` (never after a negatively-nudged
    /// firing note and never clobbering unrelated MPE member voices `1..=15`).
    pub(super) fn restore_unlocked_step_parameter_locks(
        &mut self,
        ctx: &mut TriggerContext<'_>,
        min_onset_timing: u32,
    ) {
        const MAX_STANDARD_CC: u8 = 128;
        const CC_WORD_BITS: u8 = 64;

        if self.scratch.fired_step_notes.is_empty() || ctx.track_idx >= ctx.per_track_events.len() {
            return;
        }
        let timing = min_onset_timing;
        let channel = Self::MPE_MASTER_CHANNEL;

        // Build union stack bitmask strictly from notes that passed condition + probability gates.
        let mut step_mask = [0u64; 2];
        let mut step_has_slide = false;
        for fired in &self.scratch.fired_step_notes {
            let note = &self.scratch_notes[fired.note_idx];
            for (name, val) in &note.parameter_locks {
                if name == "slide" {
                    if *val > SLIDE_ACTIVE_THRESHOLD {
                        step_has_slide = true;
                    }
                    continue;
                }
                if name == "preset" || name == "sound" {
                    continue;
                }
                let cc = Self::map_param_name_to_cc(name);
                if cc < MAX_STANDARD_CC && cc != Self::CC_SAMPLE_START_OFFSET {
                    Self::set_track_cc_lock_bit(&mut step_mask, cc);
                }
            }
        }

        if !step_has_slide {
            self.sync_slide_cc_locks(channel, timing, None, ctx);
        }

        // Restore any previously locked post-NoteOn CC that is NOT locked on any firing note of this step.
        if let Some(prev_mask_slot) = self.scratch.track_locked_cc_masks.get_mut(ctx.track_idx) {
            for (word_idx, &step_word) in step_mask.iter().enumerate() {
                let mut diff = prev_mask_slot[word_idx] & !step_word;
                while diff != 0 {
                    let bit = diff.trailing_zeros() as u8;
                    diff &= diff - 1;
                    let cc = (word_idx as u8) * CC_WORD_BITS + bit;
                    if cc == Self::CC_SAMPLE_START_OFFSET
                        || cc == Self::CC_PORTAMENTO_SWITCH
                        || cc == Self::CC_PORTAMENTO_TIME
                    {
                        continue;
                    }
                    prev_mask_slot[word_idx] &= !(1u64 << bit);
                    let restore_val = Self::default_unlocked_cc_value(cc);
                    ctx.per_track_events[ctx.track_idx].push(TimedMidiEvent {
                        timing,
                        event: MidiEvent::ControlChange {
                            channel,
                            controller: cc,
                            value: restore_val,
                        },
                    });
                    if let Some(slot) = self
                        .track_last_cc_values
                        .get_mut(ctx.track_idx)
                        .and_then(|track_ccs| track_ccs.get_mut(usize::from(cc)))
                    {
                        *slot = restore_val;
                    }
                }
            }
        }
    }

    /// Emits a single note's explicit parameter lock values as MIDI CC messages,
    /// handling slide interpolation and updating `track_locked_cc_masks`.
    fn emit_parameter_locks(
        &mut self,
        note_idx: usize,
        channel: u8,
        timing: u32,
        has_slide: bool,
        ctx: &mut TriggerContext<'_>,
    ) {
        // Iterate by index to avoid holding a borrow on self.scratch_notes
        let lock_count = self.scratch_notes[note_idx].parameter_locks.len();
        for lock_idx in 0..lock_count {
            let (ref name, val) = self.scratch_notes[note_idx].parameter_locks[lock_idx];
            if name == "slide" {
                if val > 0.001 {
                    self.sync_slide_cc_locks(channel, timing, Some(val), ctx);
                }
                continue;
            }
            if name == "preset" || name == "sound" {
                continue;
            }

            let cc = Self::map_param_name_to_cc(name);
            if cc == Self::CC_SAMPLE_START_OFFSET {
                continue;
            }
            let cc_idx = cc as usize;

            // Guard against CC values outside our tracking array.
            if cc_idx
                >= self
                    .track_last_cc_values
                    .get(ctx.track_idx)
                    .map_or(0, |v: &alloc::vec::Vec<_>| v.len())
            {
                debug_assert!(
                    cc_idx < crate::constants::MAX_MIDI_CC,
                    "CC index {} out of range (MAX_MIDI_CC={})",
                    cc_idx,
                    crate::constants::MAX_MIDI_CC
                );
                continue;
            }

            let last_val = self.track_last_cc_values[ctx.track_idx][cc_idx];

            if has_slide && cc != Self::CC_SAMPLE_START_OFFSET {
                self.active_slides.retain(|s| {
                    !(s.port_index == ctx.track_idx && s.channel == channel && s.controller == cc)
                });
                let sps_q32 = f64_to_i64_q32_32_soft_free(ctx.samples_per_step);
                let rem_q32 = sps_q32.saturating_add(i64::from(timing) << Q32_SHIFT);
                self.active_slides.push(ActiveSlide {
                    channel,
                    controller: cc,
                    start_value: last_val,
                    target_value: val,
                    remaining_samples: i64_q32_32_to_f64_soft_free(rem_q32),
                    total_samples: ctx.samples_per_step,
                    port_index: ctx.track_idx,
                });
            } else {
                ctx.per_track_events[ctx.track_idx].push(TimedMidiEvent {
                    timing,
                    event: MidiEvent::ControlChange {
                        channel,
                        controller: cc,
                        value: val,
                    },
                });
            }
            self.track_last_cc_values[ctx.track_idx][cc_idx] = val;
            if let Some(mask) = self.scratch.track_locked_cc_masks.get_mut(ctx.track_idx) {
                Self::set_track_cc_lock_bit(mask, cc);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use super::*;
    use crate::data_model::NoteEvent;

    const CC_CUTOFF: u8 = 74;
    const LOCKED_CUTOFF_VAL: f32 = 0.25;
    const UNLOCKED_CUTOFF_VAL: f32 = 1.0;

    #[test]
    fn test_chord_step_plock_not_clobbered_by_unlocked_sibling_note() {
        let mut engine = SequencerEngine::new();
        let mut data = SequencerData::default();
        data.resize_tracks(1);

        // Step 0: 2-note chord where Note 0 locks cutoff=0.25 and Note 1 has no parameter locks.
        let mut chord_note_0 = NoteEvent {
            step: 0.0,
            note: 60,
            velocity: 0.9,
            duration: 1.0,
            trigger: true,
            ..NoteEvent::default()
        };
        chord_note_0
            .parameter_locks
            .push(("cutoff".into(), LOCKED_CUTOFF_VAL));
        let chord_note_1 = NoteEvent {
            step: 0.0,
            note: 64,
            velocity: 0.9,
            duration: 1.0,
            trigger: true,
            ..NoteEvent::default()
        };
        data.tracks[0].patterns[0].add_note(chord_note_0);
        data.tracks[0].patterns[0].add_note(chord_note_1);

        // Step 1: unlocked note that should restore cutoff to default unlocked value (1.0).
        data.tracks[0].patterns[0].add_note(NoteEvent {
            step: 1.0,
            note: 67,
            velocity: 0.9,
            duration: 1.0,
            trigger: true,
            ..NoteEvent::default()
        });

        let mut per_track_events: Vec<Vec<TimedMidiEvent>> = vec![Vec::new()];
        let mut per_track_cv_events: Vec<Vec<TimedCvEvent>> = vec![Vec::new()];

        let mut ctx0 = TriggerContext {
            data: &data,
            track_idx: 0,
            pattern_index: 0,
            step: 0,
            frame_idx: 0,
            samples_per_step: 1000.0,
            swing: 0.0,
            humanize: 0.0,
            transpose: 0,
            velocity_multiplier: 1.0,
            active_harmony: None,
            per_track_events: &mut per_track_events,
            per_track_cv_events: &mut per_track_cv_events,
        };
        let actions0 = engine.trigger_step_notes_for_track(&mut ctx0);
        assert!(!actions0.reverse_playback);
        assert!(actions0.jump_target.is_none());

        let note_on_count = per_track_events[0]
            .iter()
            .filter(|ev| matches!(ev.event, MidiEvent::NoteOn { .. }))
            .count();
        assert_eq!(note_on_count, 2, "both chord notes on step 0 must fire");

        let step0_cc74: Vec<f32> = per_track_events[0]
            .iter()
            .filter_map(|ev| match ev.event {
                MidiEvent::ControlChange {
                    controller: CC_CUTOFF,
                    value,
                    ..
                } => Some(value),
                _ => None,
            })
            .collect();
        assert_eq!(
            step0_cc74.len(),
            1,
            "chord sibling without p-locks must not emit a trailing CC 74 restore on the same step: {step0_cc74:?}"
        );
        assert!(
            (step0_cc74[0] - LOCKED_CUTOFF_VAL).abs() < 1e-6,
            "step 0 CC 74 must remain {LOCKED_CUTOFF_VAL}, got {:?}",
            step0_cc74[0]
        );

        // Step 1 (unlocked) must now restore CC 74 to 1.0 once.
        per_track_events[0].clear();
        let mut ctx1 = TriggerContext {
            data: &data,
            track_idx: 0,
            pattern_index: 0,
            step: 1,
            frame_idx: 0,
            samples_per_step: 1000.0,
            swing: 0.0,
            humanize: 0.0,
            transpose: 0,
            velocity_multiplier: 1.0,
            active_harmony: None,
            per_track_events: &mut per_track_events,
            per_track_cv_events: &mut per_track_cv_events,
        };
        let actions1 = engine.trigger_step_notes_for_track(&mut ctx1);
        assert!(!actions1.reverse_playback);
        assert!(actions1.jump_target.is_none());

        let step1_cc74: Vec<f32> = per_track_events[0]
            .iter()
            .filter_map(|ev| match ev.event {
                MidiEvent::ControlChange {
                    controller: CC_CUTOFF,
                    value,
                    ..
                } => Some(value),
                _ => None,
            })
            .collect();
        assert_eq!(
            step1_cc74.len(),
            1,
            "subsequent unlocked step must emit exactly one CC 74 restoration: {step1_cc74:?}"
        );
        assert!(
            (step1_cc74[0] - UNLOCKED_CUTOFF_VAL).abs() < 1e-6,
            "unlocked step 1 must restore CC 74 to {UNLOCKED_CUTOFF_VAL}, got {:?}",
            step1_cc74[0]
        );
    }

    #[test]
    fn negative_nudge_on_step_zero_wraps_to_pattern_end_via_deferred_events() {
        let mut engine = SequencerEngine::new();
        let mut data = SequencerData::default();
        data.resize_tracks(1);
        data.tracks[0].patterns[0].length = 16;
        data.tracks[0].patterns[0].notes.push(NoteEvent {
            step: 0.0,
            note: 60,
            note_index: 60,
            velocity: 0.9,
            duration: 1.0,
            probability: 1.0,
            nudge: -0.25,
            ..Default::default()
        });

        let mut per_track_events = alloc::vec![Vec::new()];
        let mut per_track_cv_events = alloc::vec![Vec::new()];
        let mut ctx = TriggerContext {
            data: &data,
            track_idx: 0,
            pattern_index: 0,
            step: 0,
            frame_idx: 0,
            samples_per_step: 1_000.0,
            swing: 0.0,
            humanize: 0.0,
            transpose: 0,
            velocity_multiplier: 1.0,
            active_harmony: None,
            per_track_events: &mut per_track_events,
            per_track_cv_events: &mut per_track_cv_events,
        };
        let actions = engine.trigger_step_notes_for_track(&mut ctx);
        assert!(!actions.reverse_playback);
        let emitted = per_track_events[0]
            .iter()
            .find(|ev| matches!(ev.event, MidiEvent::NoteOn { note: 60, .. }))
            .expect("wrapped NoteOn must be emitted at wrapped pattern-end timing");
        assert_eq!(emitted.timing, 15_750);

        engine.update_active_notes(128, &mut per_track_events);
        assert!(
            per_track_events[0].is_empty(),
            "early-nudged step 0 note must defer beyond block 0 rather than clamping onto frame 0"
        );
        let wrapped_note = engine
            .deferred_events
            .iter()
            .find(|d| matches!(d.event.event, MidiEvent::NoteOn { note: 60, .. }))
            .expect("wrapped NoteOn must be scheduled in deferred_events");
        assert_eq!(wrapped_note.event.timing, 15_750 - 128);
    }
}
