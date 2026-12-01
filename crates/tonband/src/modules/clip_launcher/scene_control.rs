//! Scene switching, longest-clip `QueueScene`, MIDI Note-Off cleanup,
//! completed pass capture, and lock-free snapshot control methods for
//! [`ClipLauncherNode`].

use alloc::vec::Vec;

use super::{
    ClipLauncherNode,
    session_scene::{
        ActiveSessionMidiTracker, PendingTrackLaunch, QueuedSceneState, STOP_QUEUE_SENTINEL,
        SceneSwitch, SessionCompletedClipPass, SessionRuntimeSnapshot, SessionTrackNoteOff,
        compute_queued_scene_launch_beat_q64, compute_scene_length_beats_q64, resolve_scene_switch,
    },
    state::{TransportMode, is_quantization_disabled},
};
use crate::{events::MidiEvent, triple_buffer::TripleBufferConsumer};

impl ClipLauncherNode {
    /// Returns every session track to Arrangement playback, cancelling any queued scene
    /// and emitting deterministic `MidiEvent::NoteOff` events for all active MIDI notes.
    pub fn return_to_arrangement(&mut self) {
        self.cancel_queued_scene_inner();
        for track_idx in 0..self.track_count {
            self.session_scene.flush_track_midi_notes_queued(track_idx);
            self.session_scene.pending_track_launches[track_idx] = None;
            self.session_scene.stop_at_beat_q64[track_idx] = None;
            self.session_scene.clip_pass_count[track_idx] = 0;
            self.clip_play_time_q64[track_idx] = 0;
            self.last_synced_play_time_bits[track_idx] = 0.0_f64.to_bits();
            self.state.resync_track(track_idx);
        }
        self.session_scene.current_scene = None;
        self.session_scene.previous_scene = None;
        self.session_scene.current_scene_start_beat_q64 = 0;
        self.session_scene.current_scene_length_q64 = 0;
        self.state.transport_mode = TransportMode::Arrangement;
        self.publish_runtime_snapshot();
    }

    /// Sets per-slot stop-button behavior (`true` stops on empty slot; `false` inherits/continues).
    pub fn set_slot_stop_button_enabled(
        &mut self,
        track_idx: usize,
        slot_idx: usize,
        enabled: bool,
    ) {
        self.state
            .set_slot_stop_button_enabled(track_idx, slot_idx, enabled);
    }

    /// Returns the cycle length in beats of `scene_idx`:
    /// `max(quantize_grid_beats, longest_active_scene_clip_length_beats)`.
    #[must_use]
    pub fn scene_length_beats(&self, scene_idx: usize) -> f64 {
        let len_q64 = compute_scene_length_beats_q64(
            &self.state,
            self.track_count,
            scene_idx,
            self.session_scene.current_scene,
        );
        crate::fast_math::i128_q64_to_f64_soft_free(len_q64)
    }

    /// Returns the currently active scene index, if any.
    #[must_use]
    pub const fn active_scene(&self) -> Option<usize> {
        self.session_scene.current_scene
    }

    /// Returns the queued scene index waiting for its scheduled beat boundary, if any.
    #[must_use]
    pub fn queued_scene(&self) -> Option<usize> {
        self.session_scene.queued_scene.map(|q| q.scene_idx)
    }

    /// Returns the target global launch beat of the currently queued scene, if any.
    #[must_use]
    pub fn queued_scene_launch_beat(&self) -> Option<f64> {
        self.session_scene
            .queued_scene
            .map(|q| crate::fast_math::i128_q64_to_f64_soft_free(q.launch_at_beat_q64))
    }

    /// Returns the pending beat-scheduled stop beat for `track_idx`, if any.
    #[must_use]
    pub fn pending_stop_beat(&self, track_idx: usize) -> Option<f64> {
        self.session_scene
            .stop_at_beat_q64
            .get(track_idx)
            .copied()
            .flatten()
            .map(crate::fast_math::i128_q64_to_f64_soft_free)
    }

    /// Launches `scene_idx` honoring 4-state [`SceneSwitch`] semantics: immediately when
    /// quantization is disabled, or scheduled on the next quantization grid boundary.
    pub fn launch_scene(&mut self, scene_idx: usize) {
        self.sync_global_pos_from_state();
        self.sync_play_times_from_state();
        if is_quantization_disabled(self.state.quantization) {
            self.launch_scene_immediate(scene_idx);
        } else {
            let quant_q64 = crate::fast_math::f64_to_i128_q64_soft_free(self.state.quantization);
            let target_beat_q64 =
                (self.last_global_pos_q64.div_euclid(quant_q64) + 1).saturating_mul(quant_q64);
            self.schedule_scene_at_beat_q64(scene_idx, target_beat_q64);
        }
    }

    /// Launches `scene_idx` immediately at the current global timeline beat using 4-state
    /// [`SceneSwitch`] resolution, emitting Note-Offs on switched/stopped tracks.
    pub fn launch_scene_immediate(&mut self, scene_idx: usize) {
        self.sync_global_pos_from_state();
        self.sync_play_times_from_state();
        self.cancel_queued_scene_inner();
        let prev_active_scene = self.session_scene.current_scene;
        let launch_beat_q64 = self.last_global_pos_q64;

        for track_idx in 0..self.track_count {
            let track_prev = self.state.playing_clip_index[track_idx].or(prev_active_scene);
            let sw = resolve_scene_switch(track_idx, scene_idx, track_prev, &self.state);
            self.session_scene.pending_track_launches[track_idx] = None;
            self.session_scene.stop_at_beat_q64[track_idx] = None;

            match sw {
                SceneSwitch::Play => {
                    self.record_completed_passes_up_to(track_idx, launch_beat_q64);
                    self.activate_track_slot_now(track_idx, scene_idx, launch_beat_q64, 0);
                }
                SceneSwitch::Stop => {
                    self.record_completed_passes_up_to(track_idx, launch_beat_q64);
                    self.stop_track_inner(track_idx);
                }
                SceneSwitch::InheritPlay => {
                    if self.state.playing_clip_index[track_idx].is_none()
                        && let Some(prev) = track_prev
                    {
                        self.activate_track_slot_now(track_idx, prev, launch_beat_q64, 0);
                    }
                }
                SceneSwitch::Continue => {}
            }
        }

        self.session_scene.previous_scene = prev_active_scene;
        self.session_scene.current_scene = Some(scene_idx);
        self.session_scene.current_scene_start_beat_q64 = launch_beat_q64;
        self.session_scene.current_scene_length_q64 = compute_scene_length_beats_q64(
            &self.state,
            self.track_count,
            scene_idx,
            prev_active_scene,
        );
        self.publish_runtime_snapshot();
    }

    /// Schedules `scene_idx` to launch once the longest clip in the currently active scene
    /// (and the quantization grid) finishes its cycle, returning the scheduled launch beat.
    pub fn queue_scene(&mut self, scene_idx: usize) -> f64 {
        self.sync_global_pos_from_state();
        self.sync_play_times_from_state();
        self.cancel_queued_scene_inner();
        let target_beat_q64 = compute_queued_scene_launch_beat_q64(
            &self.state,
            &self.session_scene,
            self.track_count,
            self.last_global_pos_q64,
            &self.clip_play_time_q64,
        );
        if target_beat_q64 <= self.last_global_pos_q64 {
            self.launch_scene_immediate(scene_idx);
        } else {
            self.schedule_scene_at_beat_q64(scene_idx, target_beat_q64);
        }
        crate::fast_math::i128_q64_to_f64_soft_free(target_beat_q64)
    }

    /// Atomically cancels any pending queued scene launch and clears all associated
    /// pending track launches and `stop_at_beat` markers without stopping active clips.
    pub fn cancel_queued_scene(&mut self) -> bool {
        let cancelled = self.cancel_queued_scene_inner();
        if cancelled {
            self.publish_runtime_snapshot();
        }
        cancelled
    }

    pub(super) fn cancel_queued_scene_inner(&mut self) -> bool {
        let Some(queued) = self.session_scene.queued_scene.take() else {
            return false;
        };
        for track_idx in 0..self.track_count {
            if let Some(pending) = self.session_scene.pending_track_launches[track_idx]
                && pending.scene_idx == queued.scene_idx
                && pending.launch_at_beat_q64 == queued.launch_at_beat_q64
            {
                self.session_scene.pending_track_launches[track_idx] = None;
                self.state.queued_clip_index[track_idx] = None;
            }
            if self.session_scene.stop_at_beat_q64[track_idx] == Some(queued.launch_at_beat_q64) {
                self.session_scene.stop_at_beat_q64[track_idx] = None;
                if self.state.queued_clip_index[track_idx] == Some(STOP_QUEUE_SENTINEL) {
                    self.state.queued_clip_index[track_idx] = None;
                }
            }
        }
        true
    }

    fn schedule_scene_at_beat_q64(&mut self, scene_idx: usize, target_beat_q64: i128) {
        self.cancel_queued_scene_inner();
        let prev_active_scene = self.session_scene.current_scene;
        let queued_scene_len_q64 = compute_scene_length_beats_q64(
            &self.state,
            self.track_count,
            scene_idx,
            prev_active_scene,
        );

        for track_idx in 0..self.track_count {
            let track_prev = self.state.playing_clip_index[track_idx].or(prev_active_scene);
            let sw = resolve_scene_switch(track_idx, scene_idx, track_prev, &self.state);
            match sw {
                SceneSwitch::Play => {
                    if self.state.playing_clip_index[track_idx].is_some() {
                        self.session_scene.stop_at_beat_q64[track_idx] = Some(target_beat_q64);
                    }
                    self.session_scene.pending_track_launches[track_idx] =
                        Some(PendingTrackLaunch {
                            target_slot: Some(scene_idx),
                            scene_idx,
                            launch_at_beat_q64: target_beat_q64,
                        });
                    self.state.queued_clip_index[track_idx] = Some(scene_idx);
                }
                SceneSwitch::Stop => {
                    self.session_scene.pending_track_launches[track_idx] = None;
                    self.session_scene.stop_at_beat_q64[track_idx] = Some(target_beat_q64);
                    self.state.queued_clip_index[track_idx] = Some(STOP_QUEUE_SENTINEL);
                }
                SceneSwitch::InheritPlay => {
                    if self.state.playing_clip_index[track_idx].is_none()
                        && let Some(prev) = track_prev
                    {
                        self.session_scene.pending_track_launches[track_idx] =
                            Some(PendingTrackLaunch {
                                target_slot: Some(prev),
                                scene_idx,
                                launch_at_beat_q64: target_beat_q64,
                            });
                        self.state.queued_clip_index[track_idx] = Some(prev);
                    }
                }
                SceneSwitch::Continue => {}
            }
        }

        self.session_scene.queued_scene = Some(QueuedSceneState {
            scene_idx,
            launch_at_beat_q64: target_beat_q64,
            scene_length_q64: queued_scene_len_q64,
        });
        self.publish_runtime_snapshot();
    }

    pub(super) fn activate_track_slot_now(
        &mut self,
        track_idx: usize,
        slot_idx: usize,
        launch_beat_q64: i128,
        sub_sample_offset_q64: i128,
    ) {
        self.session_scene.flush_track_midi_notes_queued(track_idx);
        self.state.mark_track_controlled(track_idx);
        self.state.playing_clip_index[track_idx] = Some(slot_idx);
        self.state.queued_clip_index[track_idx] = None;
        self.session_scene.pending_track_launches[track_idx] = None;
        self.session_scene.stop_at_beat_q64[track_idx] = None;
        self.clip_play_time_q64[track_idx] = sub_sample_offset_q64;
        let play_beats = crate::fast_math::i128_q64_to_f64_soft_free(sub_sample_offset_q64);
        self.state.clip_play_time_beats[track_idx] = play_beats;
        self.last_synced_play_time_bits[track_idx] = play_beats.to_bits();
        self.session_scene.clip_launch_beat_q64[track_idx] = launch_beat_q64;
        self.session_scene.clip_pass_count[track_idx] = 0;
    }

    /// Processes beat-scheduled scene transitions and legacy quantized clip triggers for
    /// `track_idx` at `current_global_q64`. Returns `true` if a beat-scheduled scene launch
    /// fired on this exact sample (so its sub-sample offset already accounts for the frame).
    pub(super) fn step_track_pending_transitions(
        &mut self,
        track_idx: usize,
        current_global_q64: i128,
        cross_boundary: bool,
        sub_sample_offset_q64: i128,
    ) -> bool {
        if let Some(pending) = self.session_scene.pending_track_launches[track_idx] {
            if current_global_q64 >= pending.launch_at_beat_q64 {
                self.record_completed_passes_up_to(track_idx, pending.launch_at_beat_q64);
                let offset = current_global_q64
                    .saturating_sub(pending.launch_at_beat_q64)
                    .max(0);
                if let Some(slot_idx) = pending.target_slot {
                    self.activate_track_slot_now(
                        track_idx,
                        slot_idx,
                        pending.launch_at_beat_q64,
                        offset,
                    );
                    return true;
                }
                self.stop_track_inner(track_idx);
            }
            return false;
        }

        if let Some(stop_beat_q64) = self.session_scene.stop_at_beat_q64[track_idx] {
            if current_global_q64 >= stop_beat_q64 {
                self.record_completed_passes_up_to(track_idx, stop_beat_q64);
                self.stop_track_inner(track_idx);
            }
            return false;
        }

        if cross_boundary && let Some(queued_idx) = self.state.queued_clip_index[track_idx] {
            let boundary_q64 = current_global_q64.saturating_sub(sub_sample_offset_q64);
            self.record_completed_passes_up_to(track_idx, boundary_q64);
            self.session_scene.flush_track_midi_notes_queued(track_idx);
            self.state.mark_track_controlled(track_idx);
            if queued_idx == STOP_QUEUE_SENTINEL {
                self.state.playing_clip_index[track_idx] = None;
                self.clip_play_time_q64[track_idx] = 0;
            } else {
                self.state.playing_clip_index[track_idx] = Some(queued_idx);
                self.clip_play_time_q64[track_idx] = sub_sample_offset_q64;
                self.session_scene.clip_launch_beat_q64[track_idx] = boundary_q64;
            }
            self.session_scene.clip_pass_count[track_idx] = 0;
            self.state.queued_clip_index[track_idx] = None;
        }

        false
    }

    /// Promotes `queued_scene` to `current_scene` once `current_global_q64` reaches its launch beat.
    pub(super) const fn advance_queued_scene_if_due(&mut self, current_global_q64: i128) {
        if let Some(queued) = self.session_scene.queued_scene
            && current_global_q64 >= queued.launch_at_beat_q64
        {
            self.session_scene.previous_scene = self.session_scene.current_scene;
            self.session_scene.current_scene = Some(queued.scene_idx);
            self.session_scene.current_scene_start_beat_q64 = queued.launch_at_beat_q64;
            self.session_scene.current_scene_length_q64 = queued.scene_length_q64;
            self.session_scene.queued_scene = None;
        }
    }

    /// Detects loop wrap on `track_idx`, recording completed passes and flushing active MIDI notes.
    pub(super) fn handle_loop_wrap_if_crossed(
        &mut self,
        track_idx: usize,
        playing_idx: usize,
        clip_id: usize,
        cycle_q64: i128,
        prev_play_q64: i128,
        new_play_q64: i128,
    ) {
        if cycle_q64 <= 0 || new_play_q64 < cycle_q64 {
            return;
        }
        let prev_pass = prev_play_q64.max(0).div_euclid(cycle_q64) as u64;
        let new_pass = new_play_q64.div_euclid(cycle_q64) as u64;
        if new_pass <= prev_pass {
            return;
        }
        self.session_scene.flush_track_midi_notes_queued(track_idx);
        let launch_beat_q64 = self.session_scene.clip_launch_beat_q64[track_idx];
        let start_from = self.session_scene.clip_pass_count[track_idx].max(prev_pass);
        for pass_idx in start_from..new_pass {
            let start_q64 =
                launch_beat_q64.saturating_add(i128::from(pass_idx).saturating_mul(cycle_q64));
            let end_q64 = start_q64.saturating_add(cycle_q64);
            self.session_scene
                .completed_passes
                .push(SessionCompletedClipPass {
                    track_idx,
                    scene_idx: playing_idx,
                    clip_id,
                    start_beat: crate::fast_math::i128_q64_to_f64_soft_free(start_q64),
                    end_beat: crate::fast_math::i128_q64_to_f64_soft_free(end_q64),
                    pass_count: pass_idx + 1,
                });
        }
        if new_pass > self.session_scene.clip_pass_count[track_idx] {
            self.session_scene.clip_pass_count[track_idx] = new_pass;
        }
    }

    pub(super) fn record_completed_passes_up_to(
        &mut self,
        track_idx: usize,
        target_beat_q64: i128,
    ) {
        let Some(playing_idx) = self
            .state
            .playing_clip_index
            .get(track_idx)
            .copied()
            .flatten()
        else {
            return;
        };
        let Some(clip) = self.state.get_slot(track_idx, playing_idx) else {
            return;
        };
        let loop_len_q32 = crate::fast_math::f64_to_i64_q32_32_soft_free(clip.loop_length_beats);
        if loop_len_q32 <= 0 {
            return;
        }
        let cycle_q32 = match clip.play_mode.cycle_beats_q32(loop_len_q32) {
            Some(cycle) => cycle,
            None => loop_len_q32,
        };
        if cycle_q32 <= 0 {
            return;
        }
        let cycle_q64 = i128::from(cycle_q32) << crate::fast_math::Q32_SHIFT;
        let launch_beat_q64 = self.session_scene.clip_launch_beat_q64[track_idx];
        let elapsed_q64 = target_beat_q64.saturating_sub(launch_beat_q64);
        if elapsed_q64 < cycle_q64 {
            return;
        }
        let completed_total = elapsed_q64.div_euclid(cycle_q64) as u64;
        let prev_recorded = self.session_scene.clip_pass_count[track_idx];
        let clip_id = clip.pattern_index;
        for pass_idx in prev_recorded..completed_total {
            let start_q64 =
                launch_beat_q64.saturating_add(i128::from(pass_idx).saturating_mul(cycle_q64));
            let end_q64 = start_q64.saturating_add(cycle_q64);
            self.session_scene
                .completed_passes
                .push(SessionCompletedClipPass {
                    track_idx,
                    scene_idx: playing_idx,
                    clip_id,
                    start_beat: crate::fast_math::i128_q64_to_f64_soft_free(start_q64),
                    end_beat: crate::fast_math::i128_q64_to_f64_soft_free(end_q64),
                    pass_count: pass_idx + 1,
                });
        }
        if completed_total > prev_recorded {
            self.session_scene.clip_pass_count[track_idx] = completed_total;
        }
    }

    pub(super) fn record_one_shot_completion(
        &mut self,
        track_idx: usize,
        playing_idx: usize,
        loop_len_q32: i64,
    ) {
        if loop_len_q32 <= 0 {
            return;
        }
        let Some(clip) = self.state.get_slot(track_idx, playing_idx) else {
            return;
        };
        let clip_id = clip.pattern_index;
        let len_q64 = i128::from(loop_len_q32) << crate::fast_math::Q32_SHIFT;
        let start_q64 = self.session_scene.clip_launch_beat_q64[track_idx];
        let end_q64 = start_q64.saturating_add(len_q64);
        let pass_count = self.session_scene.clip_pass_count[track_idx].saturating_add(1);
        self.session_scene.clip_pass_count[track_idx] = pass_count;
        self.session_scene
            .completed_passes
            .push(SessionCompletedClipPass {
                track_idx,
                scene_idx: playing_idx,
                clip_id,
                start_beat: crate::fast_math::i128_q64_to_f64_soft_free(start_q64),
                end_beat: crate::fast_math::i128_q64_to_f64_soft_free(end_q64),
                pass_count,
            });
    }

    /// Tracks an active MIDI event on `track_idx` for automatic Note-Off cleanup.
    pub fn record_session_midi_event(&mut self, track_idx: usize, event: &MidiEvent) {
        if let Some(tracker) = self.session_scene.midi_trackers.get_mut(track_idx) {
            tracker.track_event(event);
        }
    }

    /// Marks `(channel, note)` sounding on `track_idx` in O(1) without allocating.
    pub fn record_session_note_on(&mut self, track_idx: usize, channel: u8, note: u8) {
        if let Some(tracker) = self.session_scene.midi_trackers.get_mut(track_idx) {
            tracker.note_on(channel, note);
        }
    }

    /// Marks `(channel, note)` released on `track_idx` in O(1) without allocating.
    pub fn record_session_note_off(&mut self, track_idx: usize, channel: u8, note: u8) {
        if let Some(tracker) = self.session_scene.midi_trackers.get_mut(track_idx) {
            tracker.note_off(channel, note);
        }
    }

    /// Returns the number of currently active MIDI notes tracked on `track_idx`.
    #[must_use]
    pub fn active_midi_note_count(&self, track_idx: usize) -> u32 {
        self.session_scene
            .midi_trackers
            .get(track_idx)
            .map_or(0, ActiveSessionMidiTracker::active_count)
    }

    /// Returns the number of queued Note-Off events awaiting drain.
    #[must_use]
    pub const fn pending_note_off_count(&self) -> usize {
        self.session_scene.pending_note_offs.len()
    }

    /// Drains queued Note-Off events across all tracks into `out` without allocating.
    pub fn drain_pending_note_offs_into(&mut self, out: &mut [SessionTrackNoteOff]) -> usize {
        self.session_scene.pending_note_offs.drain_into(out)
    }

    /// Drains all queued Note-Off events via callback `emit` without allocating.
    pub fn drain_pending_note_offs_with<F: FnMut(SessionTrackNoteOff)>(
        &mut self,
        emit: F,
    ) -> usize {
        self.session_scene.pending_note_offs.drain_with(emit)
    }

    /// Drains queued Note-Off events for `track_idx` into `out` without allocating.
    pub fn drain_track_note_offs_into(&mut self, track_idx: usize, out: &mut [MidiEvent]) -> usize {
        self.session_scene
            .pending_note_offs
            .drain_for_track_into(track_idx, out)
    }

    /// Drains all buffered [`SessionCompletedClipPass`] records for session-to-arrangement capture.
    #[must_use]
    pub fn drain_completed_passes(&mut self) -> Vec<SessionCompletedClipPass> {
        self.session_scene.completed_passes.drain_vec()
    }

    /// Drains buffered [`SessionCompletedClipPass`] records into `out` without allocating.
    pub fn drain_completed_passes_into(&mut self, out: &mut [SessionCompletedClipPass]) -> usize {
        self.session_scene.completed_passes.drain_into(out)
    }

    /// Returns the number of unread completed clip passes currently buffered.
    #[must_use]
    pub const fn completed_pass_count(&self) -> usize {
        self.session_scene.completed_passes.len()
    }

    /// Detaches the wait-free `TripleBufferConsumer<SessionRuntimeSnapshot>` for UI reads.
    #[must_use]
    pub const fn take_runtime_snapshot_consumer(
        &mut self,
    ) -> Option<TripleBufferConsumer<SessionRuntimeSnapshot>> {
        self.session_scene.take_snapshot_consumer()
    }

    /// Attaches a fresh pre-warmed `TripleBuffer<SessionRuntimeSnapshot>` and returns its consumer.
    #[must_use]
    pub fn attach_runtime_snapshot_channel(
        &mut self,
    ) -> TripleBufferConsumer<SessionRuntimeSnapshot> {
        let consumer = self.session_scene.attach_snapshot_channel(self.track_count);
        self.publish_runtime_snapshot();
        consumer
    }

    /// Returns a mutable reference to the internal snapshot consumer if not yet detached.
    #[must_use]
    pub const fn snapshot_consumer_mut(
        &mut self,
    ) -> Option<&mut TripleBufferConsumer<SessionRuntimeSnapshot>> {
        self.session_scene.snapshot_consumer_mut()
    }

    /// Publishes an uncapped wait-free [`SessionRuntimeSnapshot`] to the triple buffer.
    pub fn publish_runtime_snapshot(&mut self) {
        self.session_scene.publish_snapshot(
            &self.state,
            self.track_count,
            self.last_global_pos_q64,
            &self.clip_play_time_q64,
        );
    }
}
