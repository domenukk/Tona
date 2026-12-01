use alloc::vec::Vec;

use fast_rands::Rand;

use super::{commands::SequencerCommand, node::SequencerNode};
use crate::{
    events::{TimedCvEvent, TimedMidiEvent},
    fast_math::{
        FastMathExt, Q32_ONE_I64, f32_to_i64_q32_32_soft_free, f64_to_f32_soft_free,
        f64_to_i64_q32_32_soft_free, i64_q32_32_to_f64_soft_free, q32_round_int,
        samples_per_beat_q64, samples_per_step_q64,
    },
    graph::{AudioBufferPool, DataBatch, DataValue, GraphMessage, ProcessContext},
};

mod outputs;
mod playback;
#[cfg(test)]
mod tests;

const SPLICE_DEFAULT_CROSSFADE_BEATS_F32: f32 = 0.05;
const RETRO_MIN_DURATION_BEATS_Q32: i64 = Q32_ONE_I64 / 8;
const RETRO_STEPS_PER_BEAT_I64: i64 = 4;

impl SequencerNode {
    /// Resets transient sequencer step, clock, engine, and recorder state while preserving pattern data and parameters.
    pub fn reset_impl(&mut self) {
        self.current_step = usize::MAX;
        self.song_position = 0;
        self.clock.reset();
        self.engine.reset();
        self.recorder.reset();
        self.pending_midi.clear();
        self.per_track_step.fill(0);
        self.per_track_ping_pong_rev.fill(false);
        self.per_track_step_offset.fill(0);
        self.per_track_step_direction.fill(1);
        self.current_cv.fill((0.0, 0.0));
        for evs in &mut self.per_track_events {
            evs.clear();
        }
        for cvs in &mut *self.per_track_cv_events {
            cvs.clear();
        }
        self.current_position_beats = 0.0;
        self.length_overrides_scratch.fill(None);
        self.pattern_overrides_scratch.fill(None);
        self.last_pattern_overrides.fill(None);
        self.per_track_last_abs_step.fill(None);
        self.per_track_last_time_div_bits.fill(1.0_f32.to_bits());
        self.last_recording = 0.0;
        self.last_pattern = -1.0;
        self.last_pattern_len = -2.0;
        self.last_track = -1.0;
    }

    pub fn handle_midi_event_impl(&mut self, event: crate::events::TimedMidiEvent) {
        self.pending_midi.push(event);
    }

    #[must_use]
    pub(crate) fn max_pattern_slot_count(&self) -> usize {
        self.sequence_data
            .tracks
            .iter()
            .fold(crate::data_model::PATTERNS_PER_TRACK, |acc, t| {
                acc.max(t.patterns.len())
            })
    }

    pub fn handle_message_impl(&mut self, message: GraphMessage) {
        match message {
            GraphMessage::MidiEvent(events) => self.handle_midi_event_batch(events),
            GraphMessage::UpdateSequencer(data) => self.handle_update_sequencer(*data),
            GraphMessage::Custom(msg) => self.handle_custom(msg.as_ref()),
            GraphMessage::SetRecording(rec) => self.handle_set_recording(rec),
            GraphMessage::SetActiveTrack(idx) if idx < self.track_count => {
                self.handle_set_active_track(idx);
            }
            GraphMessage::SetPattern(idx) if idx < self.max_pattern_slot_count() => {
                self.handle_set_pattern(idx);
            }
            GraphMessage::TriggerPad(pad) => self.handle_trigger_pad(pad),
            GraphMessage::ReleasePad(pad) => self.handle_release_pad(pad),
            GraphMessage::TriggerNote { note, velocity } => {
                self.handle_trigger_note(note, velocity);
            }
            GraphMessage::ReleaseNote { note } => self.handle_release_note(note),
            // GraphMessage::SetMasterOutput: Handled at engine level
            _ => {
                crate::logging::debug!(
                    "Unhandled GraphMessage in SequencerNode::handle_message: {message:?}"
                );
            }
        }
    }

    fn handle_midi_event_batch(&mut self, events: Vec<crate::events::TimedMidiEvent>) {
        use crate::buffer_pool::Poolable;
        self.pending_midi.extend_from_slice(&events);
        crate::events::TimedMidiEvent::return_to_global(events);
    }

    pub(super) fn ensure_track_capacity(&mut self) {
        use super::node::{PER_TRACK_EVENT_CAPACITY, new_preallocated_cv_lane};
        let count = self.track_count;
        while self.per_track_events.len() < count {
            self.per_track_events
                .push(Vec::with_capacity(PER_TRACK_EVENT_CAPACITY));
        }
        while self.per_track_cv_events.len() < count {
            self.per_track_cv_events
                .push(Vec::with_capacity(PER_TRACK_EVENT_CAPACITY));
        }
        if self.current_cv.len() < count {
            self.current_cv.resize(count, (0.0, 0.0));
        }
        while self.cv1_lanes.len() < count {
            self.cv1_lanes.push(new_preallocated_cv_lane());
        }
        while self.cv2_lanes.len() < count {
            self.cv2_lanes.push(new_preallocated_cv_lane());
        }
        if self.length_overrides_scratch.len() < count {
            self.length_overrides_scratch.resize(count, None);
        }
        if self.pattern_overrides_scratch.len() < count {
            self.pattern_overrides_scratch.resize(count, None);
        }
        if self.last_pattern_overrides.len() < count {
            self.last_pattern_overrides.resize(count, None);
        }
        if self.per_track_step.len() < count {
            self.per_track_step.resize(count, 0);
        }
        if self.per_track_ping_pong_rev.len() < count {
            self.per_track_ping_pong_rev.resize(count, false);
        }
        if self.per_track_step_offset.len() < count {
            self.per_track_step_offset.resize(count, 0);
        }
        if self.per_track_step_direction.len() < count {
            self.per_track_step_direction.resize(count, 1);
        }
        if self.per_track_last_abs_step.len() < count {
            self.per_track_last_abs_step.resize(count, None);
        }
        if self.per_track_last_time_div_bits.len() < count {
            self.per_track_last_time_div_bits
                .resize(count, 1.0_f32.to_bits());
        }
    }

    pub(crate) fn rebuild_automation_targets(&mut self) {
        if !self.automation_targets_up_to_date() {
            self.automation_targets = self.collect_unique_automation_targets();
        }
    }

    /// Swaps `incoming` with `self.sequence_data` in-place so the caller can retire the displaced
    /// `Box<SequencerData>` onto a deferred-drop ring with zero real-time heap allocations or drops.
    pub fn swap_sequencer_data_in_place(
        &mut self,
        incoming: &mut crate::data_model::SequencerData,
    ) {
        self.groove_amount = incoming.groove_amount;
        core::mem::swap(&mut self.sequence_data, incoming);
        let track_len = self.sequence_data.tracks.len();
        if track_len >= self.track_count {
            self.track_count = track_len;
        } else {
            self.sequence_data.resize_tracks(self.track_count);
        }
        self.ensure_track_capacity();
        if !self.automation_targets_up_to_date() {
            let fresh = self.collect_unique_automation_targets();
            let old_targets = core::mem::replace(&mut self.automation_targets, fresh);
            if !old_targets.is_empty()
                && let Some(first_track) = incoming.tracks.first_mut()
                && let Some(first_pat) = first_track.patterns.first_mut()
            {
                for retired_str in old_targets {
                    first_pat.automation_lanes.push((
                        alloc::borrow::Cow::Owned(retired_str),
                        crate::data_model::AutomationLane::default(),
                    ));
                }
            }
        }
    }

    fn handle_update_sequencer(&mut self, data: crate::data_model::SequencerData) {
        self.groove_amount = data.groove_amount;
        self.sequence_data = data;
        let track_len = self.sequence_data.tracks.len();
        self.track_count = track_len.max(self.track_count);
        self.sequence_data.resize_tracks(self.track_count);
        self.ensure_track_capacity();
        self.rebuild_automation_targets();
    }

    fn handle_custom(&mut self, msg: &dyn crate::graph::CustomGraphMessage) {
        if let Some(cmd) = msg.as_any().downcast_ref::<SequencerCommand>() {
            self.handle_sequencer_command(cmd);
            return;
        }

        if let Some(state) = msg
            .as_any()
            .downcast_ref::<crate::data_model::SequencerState>()
        {
            self.handle_sequencer_state(state);
        } else if let Some(data) = msg
            .as_any()
            .downcast_ref::<crate::data_model::SequencerData>()
        {
            self.handle_sequencer_data(data);
        }
    }

    fn handle_sequencer_command(&mut self, cmd: &SequencerCommand) {
        match cmd {
            SequencerCommand::SetTrackCount(count) => self.handle_set_track_count(*count),
            SequencerCommand::SetGlobalLength(len) => self.handle_set_global_length(*len),
            SequencerCommand::SetGrooveAmount(amount) => self.handle_set_groove_amount(*amount),
            SequencerCommand::SetTrackSwing(track, amount) => {
                self.handle_set_track_swing(*track, *amount);
            }
            SequencerCommand::SetArpMode(track, mode) => self.handle_set_arp_mode(*track, *mode),
            SequencerCommand::GenerateEuclidean(track) => self.handle_generate_euclidean(*track),
            SequencerCommand::MutatePattern(track, amount) => {
                self.handle_mutate_pattern(*track, *amount);
            }
            SequencerCommand::SetPlaybackDirection(track, dir) => {
                self.handle_set_playback_direction(*track, *dir);
            }
            SequencerCommand::SetTrackMute(track, mute) => {
                self.handle_set_track_mute(*track, *mute);
            }
            SequencerCommand::SetTrackSolo(track, solo) => {
                self.handle_set_track_solo(*track, *solo);
            }
            SequencerCommand::SpliceZone(track, beat) => self.handle_splice_zone(*track, *beat),
            SequencerCommand::RecordAutomation(track, param, val) => {
                self.handle_record_automation(*track, param, *val);
            }
            SequencerCommand::SetPreviewMode(mode) => self.handle_set_preview_mode(*mode),
            SequencerCommand::AuditionStep(track, step) => {
                self.handle_audition_step(*track, *step);
            }
            SequencerCommand::StopAudition(track, step) => {
                self.handle_stop_audition(*track, *step);
            }
            SequencerCommand::DumpRetrospectiveMidi => self.handle_dump_retrospective_midi(),
        }
    }

    fn flush_active_notes_for_pattern_switch(&mut self) {
        self.ensure_track_capacity();
        for events in &mut self.per_track_events {
            events.clear();
        }
        self.engine.flush_active_notes(&mut self.per_track_events);
        for (port_index, track_events) in self.per_track_events.iter_mut().enumerate() {
            for event in track_events.drain(..) {
                self.engine.deferred_events.push(
                    crate::modules::sequencer::engine::DeferredTrackMidiEvent { port_index, event },
                );
            }
        }
    }

    fn handle_sequencer_state(&mut self, state: &crate::data_model::SequencerState) {
        let pat_idx = state.current_pattern_index;
        let timing_grid_changed = self
            .sequence_data
            .tracks
            .iter()
            .zip(state.sequencer_data.tracks.iter())
            .any(|(old_t, new_t)| {
                match (old_t.patterns.get(pat_idx), new_t.patterns.get(pat_idx)) {
                    (Some(op), Some(np)) => {
                        op.length != np.length || (op.time_division - np.time_division).abs() > 1e-5
                    }
                    _ => false,
                }
            });
        if self.current_pattern_index != state.current_pattern_index
            || self.song_mode != state.song_mode
            || timing_grid_changed
        {
            self.flush_active_notes_for_pattern_switch();
            self.per_track_last_abs_step.fill(None);
        }

        self.preview_mode = state.preview_mode;
        self.groove_amount = state.sequencer_data.groove_amount;
        self.sequence_data.clone_from(&state.sequencer_data);
        let track_len = self.sequence_data.tracks.len();
        self.track_count = track_len.max(self.track_count);
        self.sequence_data.resize_tracks(self.track_count);
        self.ensure_track_capacity();
        self.song_mode = state.song_mode;
        self.song_sequence.clone_from(&state.song_sequence);
        self.song_harmony.clone_from(&state.song_harmony);
        self.current_pattern_index = state.current_pattern_index;
        self.active_track_index = state.active_track_index;
        self.last_pattern = self.pattern;
        self.last_track = self.track;
        self.rebuild_automation_targets();
    }

    fn handle_sequencer_data(&mut self, data: &crate::data_model::SequencerData) {
        self.groove_amount = data.groove_amount;
        self.sequence_data.clone_from(data);
        let track_len = self.sequence_data.tracks.len();
        self.track_count = track_len.max(self.track_count);
        self.sequence_data.resize_tracks(self.track_count);
        self.ensure_track_capacity();
        self.rebuild_automation_targets();
    }

    fn handle_set_track_count(&mut self, count: usize) {
        self.sequence_data.resize_tracks(count);
        self.track_count = self.sequence_data.tracks.len();
        self.ensure_track_capacity();
    }

    fn handle_set_global_length(&mut self, len: usize) {
        self.sequence_data.set_global_length(len);
    }

    const fn handle_set_groove_amount(&mut self, amount: f32) {
        self.groove_amount = amount;
        self.sequence_data.groove_amount = amount;
    }

    fn handle_set_track_swing(&mut self, track: usize, amount: Option<f32>) {
        if track < self.sequence_data.tracks.len() {
            self.sequence_data.tracks[track].swing = amount;
        }
    }

    fn handle_set_arp_mode(&mut self, track: usize, mode: crate::data_model::ArpMode) {
        if track < self.sequence_data.tracks.len() {
            self.sequence_data.tracks[track].arp_mode = mode;
        }
    }

    fn handle_generate_euclidean(&mut self, track: usize) {
        let current_pattern = self.current_pattern_index;
        let Some(track_ref) = self.sequence_data.tracks.get_mut(track) else {
            return;
        };
        let hits = track_ref.euclidean.hits as usize;
        let steps = track_ref.euclidean.steps as usize;
        let offset = track_ref.euclidean.offset as usize;
        let probability = track_ref.euclidean.probability;
        let euclidean_note = track_ref.euclidean.note;
        let Some(pattern) = track_ref.patterns.get_mut(current_pattern) else {
            return;
        };
        let rhythm = crate::data_model::generate_euclidean(hits, steps);
        pattern.clear();
        for (i, &is_hit) in rhythm.iter().enumerate() {
            if is_hit {
                // Apply offset (rotate right)
                let shifted_i = (i + steps - (offset % steps)) % steps;
                let step = shifted_i as f32;
                pattern.add_note(crate::data_model::NoteEvent {
                    step,
                    note: euclidean_note,
                    velocity: 1.0,
                    trigger: true,
                    duration: 0.5,
                    probability,
                    ..Default::default()
                });
            }
        }
    }

    fn handle_mutate_pattern(&mut self, track: usize, amount: f32) {
        let current_pattern = self.current_pattern_index;
        let Some(track_ref) = self.sequence_data.tracks.get_mut(track) else {
            return;
        };
        let Some(pattern) = track_ref.patterns.get_mut(current_pattern) else {
            return;
        };
        let rng = &mut self.engine.rng;
        // Basic mutation: Shift some notes, change velocities
        // Uses persistent engine RNG
        for note in &mut pattern.notes {
            // Pseudo-random chance based on amount
            let chance = (rng.next() % 100) as f32 / 100.0;
            if chance < amount {
                Self::mutate_single_note(rng, note);
            }
        }
    }

    fn mutate_single_note(rng: &mut fast_rands::StdRand, note: &mut crate::data_model::NoteEvent) {
        // Pick mutation type
        let mut_type = rng.next() % 3;
        match mut_type {
            0 => {
                // alter pitch by -1, +1, -12, or +12
                // Force a non-zero shift
                let shift = match rng.next() % 3 {
                    0 => 1,
                    1 => 12,
                    _ => 127 - 1, // -1 effectively
                };
                note.note_index = (note.note_index + shift) % 127;
            }
            1 => {
                // alter velocity by +/- 0.2
                let vel_shift = if rng.next().is_multiple_of(2) {
                    0.2
                } else {
                    -0.2
                };
                let old_vel = note.velocity;
                note.velocity = (note.velocity + vel_shift).clamp(0.1, 1.0);
                // If clamp made it identical, force it the other way
                if (note.velocity - old_vel).abs() < 0.01 {
                    note.velocity = (old_vel - vel_shift).clamp(0.1, 1.0);
                }
            }
            _ => {
                // nudge
                let r = (rng.next() % 90) + 5; // 5..95
                let old_nudge = note.nudge;
                let val = r as f32;
                note.nudge = (val / 100.0) - 0.5;
                if (note.nudge - old_nudge).abs() < 0.01 {
                    note.nudge += 0.1;
                    if note.nudge > 0.5 {
                        note.nudge = -0.4;
                    }
                }
            }
        }
    }

    fn handle_set_playback_direction(
        &mut self,
        track: usize,
        dir: crate::data_model::PlaybackDirection,
    ) {
        let current_pattern = self.current_pattern_index;
        if let Some(pat) = self
            .sequence_data
            .tracks
            .get_mut(track)
            .and_then(|t| t.patterns.get_mut(current_pattern))
        {
            pat.playback_direction = dir;
        }
    }

    fn handle_set_track_mute(&mut self, track: usize, mute: bool) {
        if track < self.sequence_data.tracks.len() {
            self.sequence_data.tracks[track].muted = mute;
        }
    }

    fn handle_set_track_solo(&mut self, track: usize, solo: bool) {
        if track < self.sequence_data.tracks.len() {
            self.sequence_data.tracks[track].soloed = solo;
        }
    }

    fn handle_splice_zone(&mut self, track: usize, beat: f64) {
        if track >= self.sequence_data.tracks.len() {
            return;
        }
        // Default crossfade of 0.05 beats (~10ms at 120bpm) to prevent clicks, computed in Q31.32 (`0` soft-float).
        let beat_q32 = f64_to_i64_q32_32_soft_free(beat);
        let crossfade_q32 = f32_to_i64_q32_32_soft_free(SPLICE_DEFAULT_CROSSFADE_BEATS_F32);
        let comping = &mut self.sequence_data.tracks[track].comping;
        let old_zones = core::mem::take(&mut comping.active_zones);
        let mut new_zones = Vec::with_capacity(old_zones.len().saturating_add(1));
        let mut spliced = false;

        for zone in old_zones {
            let start_q32 = f64_to_i64_q32_32_soft_free(zone.start_beat);
            let len_q32 = f64_to_i64_q32_32_soft_free(zone.length_beats);
            let end_q32 = start_q32.saturating_add(len_q32);
            if !spliced && beat_q32 > start_q32 && beat_q32 < end_q32 {
                let first_len_q32 = beat_q32 - start_q32;
                let second_len_q32 = len_q32 - first_len_q32;
                let clamped_fade_out_q32 = crossfade_q32.min(first_len_q32);
                let clamped_fade_in_q32 = crossfade_q32.min(second_len_q32);
                let first_fade_in_q32 =
                    f64_to_i64_q32_32_soft_free(zone.fade_in_beats).min(first_len_q32);
                let second_fade_out_q32 =
                    f64_to_i64_q32_32_soft_free(zone.fade_out_beats).min(second_len_q32);

                new_zones.push(crate::data_model::sequencer::CompZone {
                    take_id: zone.take_id.clone(),
                    start_beat: zone.start_beat,
                    length_beats: i64_q32_32_to_f64_soft_free(first_len_q32),
                    fade_in_beats: i64_q32_32_to_f64_soft_free(first_fade_in_q32),
                    fade_out_beats: i64_q32_32_to_f64_soft_free(clamped_fade_out_q32),
                    fade_curve: zone.fade_curve,
                });
                new_zones.push(crate::data_model::sequencer::CompZone {
                    take_id: zone.take_id,
                    start_beat: beat,
                    length_beats: i64_q32_32_to_f64_soft_free(second_len_q32),
                    fade_in_beats: i64_q32_32_to_f64_soft_free(clamped_fade_in_q32),
                    fade_out_beats: i64_q32_32_to_f64_soft_free(second_fade_out_q32),
                    fade_curve: zone.fade_curve,
                });
                spliced = true;
            } else {
                new_zones.push(zone);
            }
        }
        comping.active_zones = new_zones;
    }

    fn handle_record_automation(&mut self, track: usize, param: &str, val: f32) {
        let current_pattern = self.current_pattern_index;
        let fill_mode = self.sequence_data.fill_mode;
        let Some(track_ref) = self.sequence_data.tracks.get_mut(track) else {
            return;
        };
        let pat_opt = if fill_mode {
            track_ref.fill_patterns.get_mut(current_pattern)
        } else {
            track_ref.patterns.get_mut(current_pattern)
        };
        let Some(pat) = pat_opt else {
            return;
        };
        let canonical = Self::canonicalize_automation_target(param);
        let lanes = pat.active_automation_lanes_mut();
        let mut found = false;
        for (name, lane) in lanes.iter_mut() {
            if name.as_ref() == canonical {
                lane.points.push(crate::data_model::AutomationPoint {
                    position_beats: self.current_position_beats,
                    value: val,
                    curve: crate::data_model::CurveType::Linear,
                });
                found = true;
                break;
            }
        }
        if !found {
            let mut lane = crate::data_model::AutomationLane::default();
            lane.points.push(crate::data_model::AutomationPoint {
                position_beats: self.current_position_beats,
                value: val,
                curve: crate::data_model::CurveType::Linear,
            });
            lanes.push((alloc::borrow::Cow::Owned(canonical), lane));
            self.rebuild_automation_targets();
        }
    }

    const fn handle_set_preview_mode(&mut self, mode: bool) {
        self.preview_mode = mode;
    }

    fn handle_audition_step(&mut self, track: usize, step: usize) {
        self.engine.audition_step(
            &self.sequence_data,
            track,
            step,
            self.current_pattern_index,
            &mut self.per_track_events,
        );
    }

    fn handle_stop_audition(&mut self, track: usize, step: usize) {
        self.engine.stop_audition(
            &self.sequence_data,
            track,
            step,
            self.current_pattern_index,
            &mut self.per_track_events,
        );
    }

    fn handle_dump_retrospective_midi(&mut self) {
        let retro_buffer = crate::events::get_retro_midi_buffer();
        let mut captured_events = alloc::vec::Vec::new();
        while let Some(ev) = retro_buffer.events.pop() {
            captured_events.push(ev);
        }

        // If no events, nothing to do
        if captured_events.is_empty() {
            return;
        }

        // Find armed tracks
        let armed_tracks: alloc::vec::Vec<usize> = self
            .sequence_data
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| if t.armed { Some(i) } else { None })
            .collect();

        if armed_tracks.is_empty() {
            crate::logging::warn!("DumpRetrospectiveMidi: No armed tracks.");
            return;
        }

        let new_notes = Self::parse_retrospective_midi(&captured_events);

        // Apply to armed tracks
        for track_idx in armed_tracks {
            if track_idx < self.track_count
                && track_idx < self.sequence_data.tracks.len()
                && let Some(pat) = self.sequence_data.tracks[track_idx]
                    .patterns
                    .get_mut(self.current_pattern_index)
            {
                pat.active_notes_mut().extend(new_notes.iter().cloned());
            }
        }
        crate::logging::info!(
            "DumpRetrospectiveMidi: Dumped {} notes to armed tracks.",
            new_notes.len()
        );
    }

    fn parse_retrospective_midi(
        captured_events: &[crate::events::CapturedMidiEvent],
    ) -> Vec<crate::data_model::NoteEvent> {
        // Group note_on and note_off to create NoteEvents (Q31.32 beats, `0` soft-float).
        let mut active_notes: hashbrown::HashMap<(u8, u8), (i64, f32)> = hashbrown::HashMap::new();
        let mut new_notes = alloc::vec::Vec::new();

        for ev in captured_events {
            if let Some(parsed) = crate::events::MidiEvent::from_raw(&ev.raw) {
                match parsed {
                    crate::events::MidiEvent::NoteOn {
                        channel,
                        note,
                        velocity,
                    } => {
                        let beat_q32 = f64_to_i64_q32_32_soft_free(ev.known_transport_beat);
                        active_notes.insert((channel, note), (beat_q32, velocity));
                    }
                    crate::events::MidiEvent::NoteOff { channel, note, .. } => {
                        if let Some((start_beat_q32, velocity)) =
                            active_notes.remove(&(channel, note))
                        {
                            let end_beat_q32 = f64_to_i64_q32_32_soft_free(ev.known_transport_beat);
                            let duration_beats_q32 = end_beat_q32
                                .saturating_sub(start_beat_q32)
                                .max(RETRO_MIN_DURATION_BEATS_Q32);

                            // 1/16th notes = 4 steps per beat (dividing by 0.25 == multiplying by 4).
                            let step = q32_round_int(
                                start_beat_q32.saturating_mul(RETRO_STEPS_PER_BEAT_I64),
                            ) as f32;
                            let duration = q32_round_int(
                                duration_beats_q32.saturating_mul(RETRO_STEPS_PER_BEAT_I64),
                            ) as f32;

                            new_notes.push(crate::data_model::NoteEvent {
                                step: step % 128.0, // Basic clamp, could be improved
                                velocity,           // Assuming MIDI velocity
                                note,
                                note_index: note as usize,
                                duration: duration.max(1.0),
                                probability: 1.0,
                                ..Default::default()
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        new_notes
    }

    const fn handle_set_recording(&mut self, rec: bool) {
        self.recorder.recording_enabled = rec;
    }

    const fn handle_set_active_track(&mut self, idx: usize) {
        self.active_track_index = idx;
        self.last_track = self.track;
    }

    fn handle_set_pattern(&mut self, idx: usize) {
        if self.current_pattern_index != idx {
            self.flush_active_notes_for_pattern_switch();
        }
        self.current_pattern_index = idx;
        self.last_pattern = self.pattern;
    }

    fn handle_trigger_pad(&mut self, pad: usize) {
        let note = 36 + (pad as u8); // Standard MIDI Drum mapping (C2=36)
        self.pending_midi.push(crate::events::TimedMidiEvent {
            timing: 0,
            event: crate::events::MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.8,
            },
        });
    }

    fn handle_release_pad(&mut self, pad: usize) {
        let note = 36 + (pad as u8);
        self.pending_midi.push(crate::events::TimedMidiEvent {
            timing: 0,
            event: crate::events::MidiEvent::NoteOff {
                channel: 0,
                note,
                velocity: 0.0,
            },
        });
    }

    fn handle_trigger_note(&mut self, note: u8, velocity: f32) {
        self.pending_midi.push(crate::events::TimedMidiEvent {
            timing: 0,
            event: crate::events::MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity,
            },
        });
    }

    fn handle_release_note(&mut self, note: u8) {
        self.pending_midi.push(crate::events::TimedMidiEvent {
            timing: 0,
            event: crate::events::MidiEvent::NoteOff {
                channel: 0,
                note,
                velocity: 0.0,
            },
        });
    }

    pub fn process_buffer_impl(
        &mut self,
        inputs: crate::graph::DataBatch,
        frames: usize,
        pool: &mut crate::graph::AudioBufferPool,
        context: &ProcessContext<'_>,
    ) -> DataBatch {
        self.sync_parameters_from_macro();

        let (mut per_track_events, mut per_track_cv_events) = self.initialize_process_buffers();

        self.handle_inputs(
            &inputs,
            context,
            &mut per_track_events,
            &mut per_track_cv_events,
        );

        let mut length_overrides = core::mem::take(&mut *self.length_overrides_scratch);
        self.resolve_length_overrides(&inputs, &mut length_overrides);
        self.resolve_pattern_overrides(&inputs);

        let total_ports = self.track_count * 4 + 18 + self.automation_targets.len();
        let mut outputs = Self::prepare_output_batch(inputs, total_ports, pool);

        let sr_hz = f64_to_f32_soft_free(context.sample_rate);
        if !(sr_hz >= 1.0 && sr_hz.is_finite()) {
            self.per_track_events = per_track_events;
            *self.per_track_cv_events = per_track_cv_events;
            *self.length_overrides_scratch = length_overrides;
            return outputs;
        }

        let bpm = context.transport.bpm;
        let samples_per_beat_q64 = samples_per_beat_q64(sr_hz, bpm);
        let samples_per_step_base_q64 = samples_per_step_q64(sr_hz, bpm);
        if samples_per_beat_q64 <= 0 || samples_per_step_base_q64 <= 0 {
            self.per_track_events = per_track_events;
            *self.per_track_cv_events = per_track_cv_events;
            *self.length_overrides_scratch = length_overrides;
            return outputs;
        }

        let start_abs_sample = context.transport.position_samples;
        let end_abs_sample = start_abs_sample + frames as i64 - 1;

        if context.transport.playing {
            self.process_active_playback(ProcessPlaybackContext {
                start_abs_sample,
                end_abs_sample,
                frames,
                samples_per_beat_q64,
                samples_per_step_base_q64,
                length_overrides: &length_overrides,
                per_track_events: &mut per_track_events,
                per_track_cv_events: &mut per_track_cv_events,
                context,
            });
        } else if self.current_step != usize::MAX {
            self.handle_playback_stop(&mut per_track_events);
        }

        self.engine
            .update_active_notes(frames, &mut per_track_events);
        self.engine
            .update_deferred_cv_events(frames, &mut per_track_cv_events);

        self.write_outputs(WriteOutputsContext {
            outputs: &mut outputs,
            pool,
            per_track_events: &per_track_events,
            per_track_cv_events: &per_track_cv_events,
            frames,
            samples_per_beat_q64,
            start_abs_sample,
            context,
        });

        self.per_track_events = per_track_events;
        *self.per_track_cv_events = per_track_cv_events;
        *self.length_overrides_scratch = length_overrides;

        outputs
    }

    /// Synchronizes sequencer parameters from macro-level parameter values.
    fn sync_parameters_from_macro(&mut self) {
        if self.pattern != self.last_pattern {
            self.last_pattern = self.pattern;
            if self.pattern.is_finite() && self.pattern >= 0.0 {
                let idx = self.pattern.fast_round() as usize;
                if idx < self.max_pattern_slot_count() {
                    self.current_pattern_index = idx;
                }
            }
        }
        if self.pattern_len != self.last_pattern_len {
            self.last_pattern_len = self.pattern_len;
            self.length_override = if self.pattern_len >= 1.0 {
                Some(self.pattern_len.fast_round() as usize)
            } else {
                None
            };
        }
        if self.track != self.last_track {
            self.last_track = self.track;
            if self.track >= 0.0 && self.track < self.track_count as f32 {
                self.active_track_index = self.track.fast_round() as usize;
            }
        }
        if self.recording != self.last_recording {
            self.last_recording = self.recording;
            self.recorder.recording_enabled = self.recording > 0.5;
        }
        self.recording_mode = self.recording_mode_param;
        self.multi_track_record = self.multi_track_record_param > 0.5;
        self.sequence_data.groove_amount = self.groove_amount.clamp(0.0, 1.0);
        self.recorder.quantize = self.quantize > 0.5;
        self.recorder.quantize_grid = match self.quantize_grid.fast_round() as usize {
            1 => crate::data_model::QuantizeGrid::Grid1_4,
            2 => crate::data_model::QuantizeGrid::Grid1_8,
            3 => crate::data_model::QuantizeGrid::Grid1_32,
            4 => crate::data_model::QuantizeGrid::Grid1_64,
            _ => crate::data_model::QuantizeGrid::Grid1_16,
        };
    }

    /// Clears and resizes the input batch for use as the output batch.
    fn prepare_output_batch(
        mut inputs: crate::graph::DataBatch,
        total_ports: usize,
        pool: &mut crate::graph::AudioBufferPool,
    ) -> DataBatch {
        inputs.clear(pool);
        inputs.reserve_with_pool(total_ports, pool);
        for _ in 0..total_ports {
            inputs.push(DataValue::None);
        }
        inputs
    }
}

#[derive(Debug)]
pub(crate) struct ProcessPlaybackContext<'a> {
    pub(crate) start_abs_sample: i64,
    pub(crate) end_abs_sample: i64,
    pub(crate) frames: usize,
    pub(crate) samples_per_beat_q64: i128,
    pub(crate) samples_per_step_base_q64: i128,
    pub(crate) length_overrides: &'a [Option<usize>],
    pub(crate) per_track_events: &'a mut [Vec<TimedMidiEvent>],
    pub(crate) per_track_cv_events: &'a mut [Vec<TimedCvEvent>],
    pub(crate) context: &'a ProcessContext<'a>,
}

#[derive(Debug)]
pub(crate) struct TriggerCompZoneContext<'a> {
    pub(crate) zone: &'a crate::data_model::sequencer::CompZone,
    pub(crate) track_idx: usize,
    pub(crate) frame_idx: usize,
    pub(crate) samples_per_step_base_q64: i128,
    pub(crate) per_track_events: &'a mut [Vec<TimedMidiEvent>],
    pub(crate) per_track_cv_events: &'a mut [Vec<TimedCvEvent>],
    pub(crate) context: &'a ProcessContext<'a>,
}

#[derive(Debug)]
pub(crate) struct WriteOutputsContext<'a> {
    pub(crate) outputs: &'a mut DataBatch,
    pub(crate) pool: &'a mut AudioBufferPool,
    pub(crate) per_track_events: &'a [Vec<TimedMidiEvent>],
    pub(crate) per_track_cv_events: &'a [Vec<TimedCvEvent>],
    pub(crate) frames: usize,
    pub(crate) samples_per_beat_q64: i128,
    pub(crate) start_abs_sample: i64,
    pub(crate) context: &'a ProcessContext<'a>,
}
