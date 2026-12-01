//! Zero-allocation real-time block event dispatch, quantized transitions, and executed follow
//! actions for [`LiveSessionLauncher`] (`M39.7`).

use audio_engine::{
    commands::AudioCommand,
    data_model::{MidiEvent, TimedMidiEvent},
    graph::{GraphMessage, NodeId},
    modules::sequencer::engine::SequencerEngine,
};
use fast_rands::Rand as _;

use super::{
    BEAT_EPSILON, ClipActivationParams, LiveSessionLauncher, MIDI_CC_ALL_NOTES_OFF,
    MIDI_CC_ALL_SOUND_OFF, MIDI_CHANNEL_COUNT, MIN_BPM, MIN_LOOP_BEATS, PendingTrackTransition,
    PreResolvedClipEventKind, RtFollowAction, SECONDS_PER_MINUTE, SessionTrackSlotState,
};
use crate::runtime::AudioRuntime;

const fn node_id_key(node_id: NodeId) -> usize {
    node_id.0.as_u128() as usize
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FollowStepOutcome {
    LoopSame,
    SwitchSection(usize),
    StopTrack,
    ReturnArrangement,
}

#[derive(Debug, Clone, Copy)]
struct ArrangementWindowDispatch {
    track_idx: usize,
    window_start: f64,
    window_end: f64,
    block_start: f64,
    beats_per_sec: f64,
    frames: usize,
}

impl LiveSessionLauncher {
    pub(super) fn activate_clip_on_track(
        &mut self,
        runtime: &mut AudioRuntime,
        params: ClipActivationParams,
    ) {
        self.silence_track_voices(runtime, params.track_idx, params.timing, false);
        self.tracks[params.track_idx].state = SessionTrackSlotState::PlayingClip {
            section_idx: params.section_idx,
            local_beat: 0.0,
            loop_len_beats: params.loop_len_beats.max(MIN_LOOP_BEATS),
            next_clip_event_idx: 0,
            completed_repeats: 0,
            follow_action: params.follow_action,
            follow_bars: params.follow_bars.max(1),
        };
        self.tracks[params.track_idx].pending = None;
        self.record_track_launch_span(params.track_idx, params.section_idx, params.at_beat);
    }

    pub(super) fn silence_track_voices(
        &self,
        runtime: &mut AudioRuntime,
        track_idx: usize,
        timing: u32,
        hard_stop: bool,
    ) {
        let Some(track) = self.tracks.get(track_idx) else {
            return;
        };
        let node_id = track.node_id;
        let node_key = node_id_key(node_id);

        // Release every active MPE member-channel allocation owned by this track (0 RT allocs).
        for midi in 0..=127u8 {
            while let Some((ch, base_note)) = runtime.mpe_allocator.release_channel(node_key, midi)
            {
                runtime.context.state.inject_midi_event_in_place(
                    node_id,
                    TimedMidiEvent {
                        timing,
                        event: MidiEvent::NoteOff {
                            channel: ch,
                            note: base_note,
                            velocity: 0.0,
                        },
                    },
                );
            }
        }

        if track.is_sampler || hard_stop {
            runtime
                .context
                .state
                .handle_command(AudioCommand::SendNodeMessage(
                    node_id,
                    GraphMessage::HardStop,
                ));
        }

        // Send CC 123 (All Notes Off) & CC 120 (All Sound Off) across all 16 MIDI/MPE channels.
        for channel in 0..MIDI_CHANNEL_COUNT {
            runtime.context.state.inject_midi_event_in_place(
                node_id,
                TimedMidiEvent {
                    timing,
                    event: MidiEvent::ControlChange {
                        channel,
                        controller: MIDI_CC_ALL_NOTES_OFF,
                        value: 0.0,
                    },
                },
            );
            runtime.context.state.inject_midi_event_in_place(
                node_id,
                TimedMidiEvent {
                    timing,
                    event: MidiEvent::ControlChange {
                        channel,
                        controller: MIDI_CC_ALL_SOUND_OFF,
                        value: 0.0,
                    },
                },
            );
        }
    }

    fn inject_pre_resolved_event(
        runtime: &mut AudioRuntime,
        node_id: NodeId,
        is_drum: bool,
        timing: u32,
        kind: PreResolvedClipEventKind,
    ) {
        match kind {
            PreResolvedClipEventKind::NoteOn {
                midi,
                velocity,
                bend,
                sample_offset_norm,
                has_sample_offset,
            } => {
                if has_sample_offset {
                    runtime.context.state.inject_midi_event_in_place(
                        node_id,
                        TimedMidiEvent {
                            timing,
                            event: MidiEvent::ControlChange {
                                channel: 0,
                                controller: SequencerEngine::CC_SAMPLE_START_OFFSET,
                                value: sample_offset_norm,
                            },
                        },
                    );
                }
                runtime.context.state.inject_midi_event_in_place(
                    node_id,
                    TimedMidiEvent {
                        timing,
                        event: MidiEvent::NoteOn {
                            channel: 0,
                            note: midi,
                            velocity,
                        },
                    },
                );
                if !is_drum {
                    let clean_bend = if bend.is_finite() && bend.abs() > 1.0e-6 {
                        bend.clamp(-1.0, 1.0)
                    } else {
                        0.0
                    };
                    runtime.context.state.inject_midi_event_in_place(
                        node_id,
                        TimedMidiEvent {
                            timing,
                            event: MidiEvent::PitchBend {
                                channel: 0,
                                value: clean_bend,
                            },
                        },
                    );
                }
            }
            PreResolvedClipEventKind::NoteOff { midi } => {
                runtime.context.state.inject_midi_event_in_place(
                    node_id,
                    TimedMidiEvent {
                        timing,
                        event: MidiEvent::NoteOff {
                            channel: 0,
                            note: midi,
                            velocity: 0.0,
                        },
                    },
                );
            }
            PreResolvedClipEventKind::ChordOn {
                notes,
                count,
                velocity,
            } => {
                for &midi in notes.iter().take(usize::from(count)) {
                    runtime.context.state.inject_midi_event_in_place(
                        node_id,
                        TimedMidiEvent {
                            timing,
                            event: MidiEvent::NoteOn {
                                channel: 0,
                                note: midi,
                                velocity,
                            },
                        },
                    );
                }
            }
            PreResolvedClipEventKind::ChordOff { notes, count } => {
                for &midi in notes.iter().take(usize::from(count)) {
                    runtime.context.state.inject_midi_event_in_place(
                        node_id,
                        TimedMidiEvent {
                            timing,
                            event: MidiEvent::NoteOff {
                                channel: 0,
                                note: midi,
                                velocity: 0.0,
                            },
                        },
                    );
                }
            }
        }
    }

    fn dispatch_single_arrangement_slice(
        &mut self,
        runtime: &mut AudioRuntime,
        win: ArrangementWindowDispatch,
        slice_start: f64,
        slice_end: f64,
        beat_offset_in_block: f64,
    ) {
        let sr = f64::from(runtime.sample_rate.max(1.0));
        let track_idx = win.track_idx;
        let node_id = self.tracks[track_idx].node_id;
        let is_drum = self.tracks[track_idx].is_drum;
        let cur = self.tracks[track_idx].arrangement_cursor;
        let needs_seek = cur > self.tracks[track_idx].arrangement_events.len()
            || self.tracks[track_idx]
                .arrangement_events
                .get(cur)
                .is_some_and(|e| e.local_beat > slice_start + 0.5)
            || (cur > 0
                && self.tracks[track_idx]
                    .arrangement_events
                    .get(cur - 1)
                    .is_some_and(|e| e.local_beat >= slice_start - BEAT_EPSILON));
        if needs_seek {
            self.tracks[track_idx].arrangement_cursor = self.tracks[track_idx]
                .arrangement_events
                .partition_point(|e| e.local_beat < slice_start - BEAT_EPSILON);
        }
        let mut cursor = self.tracks[track_idx].arrangement_cursor;
        let ev_len = self.tracks[track_idx].arrangement_events.len();
        while cursor < ev_len {
            let ev = self.tracks[track_idx].arrangement_events[cursor];
            if ev.local_beat < slice_start - BEAT_EPSILON {
                cursor += 1;
                continue;
            }
            if ev.local_beat > slice_end + BEAT_EPSILON {
                break;
            }
            let beat_in_block = beat_offset_in_block + (ev.local_beat - slice_start).max(0.0);
            let timing = (((beat_in_block / win.beats_per_sec) * sr).round() as usize)
                .min(win.frames.saturating_sub(1)) as u32;
            Self::inject_pre_resolved_event(runtime, node_id, is_drum, timing, ev.kind);
            cursor += 1;
        }
        self.tracks[track_idx].arrangement_cursor = cursor;
    }

    fn dispatch_arrangement_window_for_track(
        &mut self,
        runtime: &mut AudioRuntime,
        win: ArrangementWindowDispatch,
    ) {
        let span = win.window_end - win.window_start;
        if span < -BEAT_EPSILON {
            return;
        }
        let base_offset = (win.window_start - win.block_start).max(0.0);
        let Some((loop_start, loop_end)) = runtime.effective_live_loop_bounds(None) else {
            self.dispatch_single_arrangement_slice(
                runtime,
                win,
                win.window_start,
                win.window_end,
                base_offset,
            );
            return;
        };
        let loop_len = (loop_end - loop_start).max(MIN_LOOP_BEATS);
        if win.window_start >= loop_start && win.window_end < loop_end - BEAT_EPSILON {
            self.dispatch_single_arrangement_slice(
                runtime,
                win,
                win.window_start,
                win.window_end,
                base_offset,
            );
            return;
        }
        let wrapped_start = loop_start + (win.window_start - loop_start).rem_euclid(loop_len);
        let avail_to_end = (loop_end - wrapped_start).max(0.0);
        if span <= avail_to_end - BEAT_EPSILON {
            self.dispatch_single_arrangement_slice(
                runtime,
                win,
                wrapped_start,
                wrapped_start + span.max(0.0),
                base_offset,
            );
        } else {
            self.dispatch_single_arrangement_slice(
                runtime,
                win,
                wrapped_start,
                loop_end,
                base_offset,
            );
            self.tracks[win.track_idx].arrangement_cursor = self.tracks[win.track_idx]
                .arrangement_events
                .partition_point(|e| e.local_beat < loop_start - BEAT_EPSILON);
            let post_span = (span - avail_to_end).max(0.0).min(loop_len);
            if post_span > BEAT_EPSILON {
                self.dispatch_single_arrangement_slice(
                    runtime,
                    win,
                    loop_start,
                    loop_start + post_span,
                    base_offset + avail_to_end,
                );
            }
        }
    }

    fn advance_playing_clip_for_track(
        &mut self,
        runtime: &mut AudioRuntime,
        track_idx: usize,
        delta_beats: f64,
        beats_per_sec: f64,
        frames: usize,
        block_end_beat: f64,
    ) {
        let sr = f64::from(runtime.sample_rate.max(1.0));
        let node_id = self.tracks[track_idx].node_id;
        let is_drum = self.tracks[track_idx].is_drum;
        let mut rem_beats = delta_beats;
        let mut elapsed_beats = 0.0_f64;

        for _ in 0..8 {
            if rem_beats <= BEAT_EPSILON {
                break;
            }
            let SessionTrackSlotState::PlayingClip {
                section_idx,
                local_beat,
                loop_len_beats,
                next_clip_event_idx,
                completed_repeats,
                follow_action,
                follow_bars,
            } = self.tracks[track_idx].state
            else {
                break;
            };

            let target_local = local_beat + rem_beats;
            let reached_end = target_local >= loop_len_beats - BEAT_EPSILON;
            let dispatch_end = if reached_end {
                loop_len_beats + BEAT_EPSILON
            } else {
                target_local
            };

            let mut ev_idx = next_clip_event_idx;
            if let Some(clip_evs) = self.tracks[track_idx].section_clips.get(section_idx) {
                while ev_idx < clip_evs.len() {
                    let ev = clip_evs[ev_idx];
                    if ev.local_beat > dispatch_end {
                        break;
                    }
                    if ev.local_beat >= local_beat - BEAT_EPSILON {
                        let beat_in_block = elapsed_beats + (ev.local_beat - local_beat).max(0.0);
                        let timing = ((((beat_in_block / beats_per_sec) * sr).round()) as usize)
                            .min(frames.saturating_sub(1))
                            as u32;
                        Self::inject_pre_resolved_event(runtime, node_id, is_drum, timing, ev.kind);
                    }
                    ev_idx += 1;
                }
            }

            if !reached_end {
                self.tracks[track_idx].state = SessionTrackSlotState::PlayingClip {
                    section_idx,
                    local_beat: target_local,
                    loop_len_beats,
                    next_clip_event_idx: ev_idx,
                    completed_repeats,
                    follow_action,
                    follow_bars,
                };
                break;
            }

            let consumed = (loop_len_beats - local_beat).max(0.0);
            elapsed_beats += consumed;
            rem_beats = (rem_beats - consumed).max(0.0);
            let boundary_timing = ((((elapsed_beats / beats_per_sec) * sr).round()) as usize)
                .min(frames.saturating_sub(1)) as u32;
            let boundary_beat = (block_end_beat - rem_beats).max(0.0);

            let next_rep = completed_repeats.saturating_add(1);
            if next_rep < follow_bars.max(1) {
                self.tracks[track_idx].state = SessionTrackSlotState::PlayingClip {
                    section_idx,
                    local_beat: 0.0,
                    loop_len_beats,
                    next_clip_event_idx: 0,
                    completed_repeats: next_rep,
                    follow_action,
                    follow_bars,
                };
                continue;
            }

            let next_target = self.resolve_follow_transition(section_idx, follow_action);
            match next_target {
                FollowStepOutcome::LoopSame => {
                    self.tracks[track_idx].state = SessionTrackSlotState::PlayingClip {
                        section_idx,
                        local_beat: 0.0,
                        loop_len_beats,
                        next_clip_event_idx: 0,
                        completed_repeats: 0,
                        follow_action,
                        follow_bars,
                    };
                }
                FollowStepOutcome::SwitchSection(next_sec_idx) => {
                    let next_len = self.sections[next_sec_idx]
                        .duration_beats
                        .max(MIN_LOOP_BEATS);
                    let (next_act, next_bars) =
                        self.effective_cell_follow_action(track_idx, next_sec_idx);
                    self.activate_clip_on_track(
                        runtime,
                        ClipActivationParams {
                            track_idx,
                            section_idx: next_sec_idx,
                            loop_len_beats: next_len,
                            follow_action: next_act,
                            follow_bars: next_bars,
                            at_beat: boundary_beat,
                            timing: boundary_timing,
                        },
                    );
                }
                FollowStepOutcome::StopTrack => {
                    self.silence_track_voices(runtime, track_idx, boundary_timing, true);
                    self.tracks[track_idx].state = SessionTrackSlotState::Stopped;
                    self.close_recorded_span_for_track(track_idx, boundary_beat);
                    break;
                }
                FollowStepOutcome::ReturnArrangement => {
                    self.silence_track_voices(runtime, track_idx, boundary_timing, false);
                    self.tracks[track_idx].state = SessionTrackSlotState::Arrangement;
                    self.tracks[track_idx].arrangement_cursor = self.tracks[track_idx]
                        .arrangement_events
                        .partition_point(|e| e.local_beat < boundary_beat - BEAT_EPSILON);
                    self.close_recorded_span_for_track(track_idx, boundary_beat);
                    break;
                }
            }
        }
    }

    fn resolve_follow_transition(
        &mut self,
        current_sec_idx: usize,
        action: RtFollowAction,
    ) -> FollowStepOutcome {
        let count = self.sections.len();
        if count == 0 {
            return FollowStepOutcome::StopTrack;
        }
        match action {
            RtFollowAction::Repeat => FollowStepOutcome::LoopSame,
            RtFollowAction::First => FollowStepOutcome::SwitchSection(0),
            RtFollowAction::Next => {
                if current_sec_idx + 1 < count {
                    FollowStepOutcome::SwitchSection(current_sec_idx + 1)
                } else {
                    FollowStepOutcome::StopTrack
                }
            }
            RtFollowAction::Random => {
                let picked = (self.rng.next() as usize) % count;
                FollowStepOutcome::SwitchSection(picked)
            }
            RtFollowAction::Section(target_idx) => {
                if target_idx < count {
                    FollowStepOutcome::SwitchSection(target_idx)
                } else {
                    FollowStepOutcome::LoopSame
                }
            }
            RtFollowAction::Stop => FollowStepOutcome::StopTrack,
            RtFollowAction::Back => FollowStepOutcome::ReturnArrangement,
        }
    }

    fn process_track_for_block(
        &mut self,
        runtime: &mut AudioRuntime,
        track_idx: usize,
        block_start: f64,
        block_end: f64,
        beats_per_sec: f64,
        frames: usize,
    ) {
        let sr = f64::from(runtime.sample_rate.max(1.0));
        if let Some(pending) = self.tracks[track_idx].pending {
            let fire_beat = match pending {
                PendingTrackTransition::LaunchClip { launch_at_beat, .. } => launch_at_beat,
                PendingTrackTransition::Stop { stop_at_beat } => stop_at_beat,
                PendingTrackTransition::ReturnToArrangement { at_beat } => at_beat,
            };
            if fire_beat <= block_end + BEAT_EPSILON {
                let pre_beats = (fire_beat - block_start).max(0.0);
                if pre_beats > BEAT_EPSILON {
                    match self.tracks[track_idx].state {
                        SessionTrackSlotState::Arrangement
                        | SessionTrackSlotState::QueuedClip {
                            continue_arrangement_until_launch: true,
                            ..
                        } => {
                            self.dispatch_arrangement_window_for_track(
                                runtime,
                                ArrangementWindowDispatch {
                                    track_idx,
                                    window_start: block_start,
                                    window_end: fire_beat - BEAT_EPSILON,
                                    block_start,
                                    beats_per_sec,
                                    frames,
                                },
                            );
                        }
                        SessionTrackSlotState::PlayingClip { .. } => {
                            self.advance_playing_clip_for_track(
                                runtime,
                                track_idx,
                                pre_beats,
                                beats_per_sec,
                                frames,
                                fire_beat,
                            );
                        }
                        SessionTrackSlotState::Stopped
                        | SessionTrackSlotState::QueuedClip { .. } => {}
                    }
                }
                let fire_timing = ((((pre_beats / beats_per_sec) * sr).round()) as usize)
                    .min(frames.saturating_sub(1)) as u32;
                match pending {
                    PendingTrackTransition::LaunchClip {
                        section_idx,
                        loop_len_beats,
                        follow_action,
                        follow_bars,
                        ..
                    } => {
                        self.activate_clip_on_track(
                            runtime,
                            ClipActivationParams {
                                track_idx,
                                section_idx,
                                loop_len_beats,
                                follow_action,
                                follow_bars,
                                at_beat: fire_beat,
                                timing: fire_timing,
                            },
                        );
                    }
                    PendingTrackTransition::Stop { .. } => {
                        self.silence_track_voices(runtime, track_idx, fire_timing, true);
                        self.tracks[track_idx].state = SessionTrackSlotState::Stopped;
                        self.tracks[track_idx].pending = None;
                        self.close_recorded_span_for_track(track_idx, fire_beat);
                    }
                    PendingTrackTransition::ReturnToArrangement { .. } => {
                        self.silence_track_voices(runtime, track_idx, fire_timing, false);
                        self.tracks[track_idx].state = SessionTrackSlotState::Arrangement;
                        self.tracks[track_idx].pending = None;
                        self.tracks[track_idx].arrangement_cursor = self.tracks[track_idx]
                            .arrangement_events
                            .partition_point(|e| e.local_beat < fire_beat - BEAT_EPSILON);
                        self.close_recorded_span_for_track(track_idx, fire_beat);
                    }
                }
                let post_beats = (block_end - fire_beat).max(0.0);
                if post_beats > BEAT_EPSILON {
                    match self.tracks[track_idx].state {
                        SessionTrackSlotState::Arrangement => {
                            self.dispatch_arrangement_window_for_track(
                                runtime,
                                ArrangementWindowDispatch {
                                    track_idx,
                                    window_start: fire_beat,
                                    window_end: block_end,
                                    block_start,
                                    beats_per_sec,
                                    frames,
                                },
                            );
                        }
                        SessionTrackSlotState::PlayingClip { .. } => {
                            self.advance_playing_clip_for_track(
                                runtime,
                                track_idx,
                                post_beats,
                                beats_per_sec,
                                frames,
                                block_end,
                            );
                        }
                        SessionTrackSlotState::Stopped
                        | SessionTrackSlotState::QueuedClip { .. } => {}
                    }
                }
                return;
            }
        }

        match self.tracks[track_idx].state {
            SessionTrackSlotState::Arrangement
            | SessionTrackSlotState::QueuedClip {
                continue_arrangement_until_launch: true,
                ..
            } => {
                self.dispatch_arrangement_window_for_track(
                    runtime,
                    ArrangementWindowDispatch {
                        track_idx,
                        window_start: block_start,
                        window_end: block_end,
                        block_start,
                        beats_per_sec,
                        frames,
                    },
                );
            }
            SessionTrackSlotState::PlayingClip { .. } => {
                let delta = (block_end - block_start).max(0.0);
                self.advance_playing_clip_for_track(
                    runtime,
                    track_idx,
                    delta,
                    beats_per_sec,
                    frames,
                    block_end,
                );
            }
            SessionTrackSlotState::Stopped | SessionTrackSlotState::QueuedClip { .. } => {}
        }
    }

    fn process_unwrapped_subblock(
        &mut self,
        runtime: &mut AudioRuntime,
        output_l: &mut [f32],
        output_r: &mut [f32],
    ) {
        let frames = output_l.len().min(output_r.len());
        if frames == 0 {
            return;
        }
        let rate_ratio = runtime.audio_pll.rate_ratio().max(0.25);
        let beats_per_sec = (runtime.bpm.max(MIN_BPM) / SECONDS_PER_MINUTE) * rate_ratio;
        let sr = f64::from(runtime.sample_rate.max(1.0));
        let delta_beats = (frames as f64 / sr) * beats_per_sec;
        let block_start = runtime.current_beat;
        let block_end = block_start + delta_beats;

        let track_count = self.tracks.len();
        for track_idx in 0..track_count {
            self.process_track_for_block(
                runtime,
                track_idx,
                block_start,
                block_end,
                beats_per_sec,
                frames,
            );
        }

        runtime.next_event_idx = runtime.sorted_events.len();
        runtime.process(&mut output_l[..frames], &mut output_r[..frames]);
    }

    fn wrap_arrangement_playhead(
        &mut self,
        runtime: &mut AudioRuntime,
        loop_start: f64,
        loop_end: f64,
        wrapped_beat: f64,
    ) {
        let loop_len = (loop_end - loop_start).max(MIN_LOOP_BEATS);
        let track_count = self.tracks.len();
        for track_idx in 0..track_count {
            if matches!(
                self.tracks[track_idx].state,
                SessionTrackSlotState::Arrangement
                    | SessionTrackSlotState::QueuedClip {
                        continue_arrangement_until_launch: true,
                        ..
                    }
            ) && !self.tracks[track_idx].is_drum
            {
                self.silence_track_voices(runtime, track_idx, 0, false);
            }
            self.tracks[track_idx].arrangement_cursor = self.tracks[track_idx]
                .arrangement_events
                .partition_point(|e| e.local_beat < wrapped_beat - BEAT_EPSILON);
            if let Some(ref mut pending) = self.tracks[track_idx].pending {
                match pending {
                    PendingTrackTransition::LaunchClip { launch_at_beat, .. } => {
                        if *launch_at_beat >= loop_end - BEAT_EPSILON {
                            *launch_at_beat = (*launch_at_beat - loop_len).max(wrapped_beat);
                        }
                    }
                    PendingTrackTransition::Stop { stop_at_beat } => {
                        if *stop_at_beat >= loop_end - BEAT_EPSILON {
                            *stop_at_beat = (*stop_at_beat - loop_len).max(wrapped_beat);
                        }
                    }
                    PendingTrackTransition::ReturnToArrangement { at_beat } => {
                        if *at_beat >= loop_end - BEAT_EPSILON {
                            *at_beat = (*at_beat - loop_len).max(wrapped_beat);
                        }
                    }
                }
            }
            if let SessionTrackSlotState::QueuedClip { launch_at_beat, .. } =
                &mut self.tracks[track_idx].state
                && *launch_at_beat >= loop_end - BEAT_EPSILON
            {
                *launch_at_beat = (*launch_at_beat - loop_len).max(wrapped_beat);
            }
        }
        let rate_ratio = runtime.audio_pll.rate_ratio().max(0.25);
        runtime.commit_pending_quantized_events_if_due(true);
        runtime.current_beat = wrapped_beat;
        runtime.next_event_idx = runtime
            .sorted_events
            .partition_point(|ev| ev.time_in_beats < wrapped_beat - BEAT_EPSILON);
        runtime.metronome_sample_pos = crate::runtime::beat_to_metronome_sample_pos(
            wrapped_beat,
            runtime.sample_rate,
            runtime.bpm.max(MIN_BPM) * rate_ratio,
        );
        runtime.sync_engine_transport();
    }

    /// Processes `output_l`/`output_r` through `runtime`, honoring independent per-track Session
    /// clip playback, quantized launches, follow actions, stopped tracks, and active arrangement
    /// loop wrapping for non-overridden tracks with **0 RT allocations**.
    pub fn process_block(
        &mut self,
        runtime: &mut AudioRuntime,
        output_l: &mut [f32],
        output_r: &mut [f32],
        loop_override: Option<(f64, f64)>,
    ) {
        let total_frames = output_l.len().min(output_r.len());
        if total_frames == 0 {
            return;
        }
        if !self.has_any_override() || !runtime.is_running {
            runtime.process_live_looping(
                &mut output_l[..total_frames],
                &mut output_r[..total_frames],
                loop_override,
            );
            return;
        }

        let explicit_loop_bounds = loop_override
            .filter(|&(s, e)| e > s + BEAT_EPSILON)
            .map(|(s, e)| (s.max(0.0), e))
            .or_else(|| {
                let g = runtime.current_graph.as_ref()?;
                if g.loop_enabled
                    && let Some((s, e)) = g.loop_region_beats
                    && e > s + BEAT_EPSILON
                {
                    Some((s.max(0.0), e))
                } else {
                    None
                }
            });
        let Some((loop_start, loop_end)) = explicit_loop_bounds else {
            self.process_unwrapped_subblock(
                runtime,
                &mut output_l[..total_frames],
                &mut output_r[..total_frames],
            );
            let post_beat = runtime.current_beat;
            runtime.next_event_idx = runtime
                .sorted_events
                .partition_point(|ev| ev.time_in_beats < post_beat - BEAT_EPSILON);
            return;
        };
        let loop_len = (loop_end - loop_start).max(MIN_LOOP_BEATS);

        if runtime.current_beat < loop_start || runtime.current_beat >= loop_end - 1.0e-9 {
            let raw_wrapped = loop_start + (runtime.current_beat - loop_start).rem_euclid(loop_len);
            let wrapped = if (raw_wrapped - loop_end).abs() < BEAT_EPSILON {
                loop_start
            } else {
                raw_wrapped
            };
            self.wrap_arrangement_playhead(runtime, loop_start, loop_end, wrapped);
        }

        let sr = f64::from(runtime.sample_rate.max(1.0));
        let mut offset = 0usize;
        while offset < total_frames {
            let remaining = total_frames - offset;
            let rate_ratio = runtime.audio_pll.rate_ratio().max(0.25);
            let beats_per_sec = (runtime.bpm.max(MIN_BPM) / SECONDS_PER_MINUTE) * rate_ratio;
            let rem_beats = (remaining as f64 / sr) * beats_per_sec;

            if runtime.current_beat + rem_beats >= loop_end - 1.0e-9 {
                let beats_to_end = (loop_end - runtime.current_beat).max(0.0);
                let frames_to_end = ((beats_to_end / beats_per_sec) * sr).round() as usize;
                let pre_frames = frames_to_end.min(remaining);
                if pre_frames > 0 {
                    self.process_unwrapped_subblock(
                        runtime,
                        &mut output_l[offset..offset + pre_frames],
                        &mut output_r[offset..offset + pre_frames],
                    );
                    offset += pre_frames;
                }
                self.wrap_arrangement_playhead(runtime, loop_start, loop_end, loop_start);
                if pre_frames == 0 && offset < total_frames {
                    let step = remaining.min(256);
                    self.process_unwrapped_subblock(
                        runtime,
                        &mut output_l[offset..offset + step],
                        &mut output_r[offset..offset + step],
                    );
                    offset += step;
                }
            } else {
                self.process_unwrapped_subblock(
                    runtime,
                    &mut output_l[offset..offset + remaining],
                    &mut output_r[offset..offset + remaining],
                );
                offset += remaining;
            }
        }

        let post_beat = runtime.current_beat;
        runtime.next_event_idx = runtime
            .sorted_events
            .partition_point(|ev| ev.time_in_beats < post_beat - BEAT_EPSILON);
    }
}
