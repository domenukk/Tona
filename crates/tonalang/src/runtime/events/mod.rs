//! Audio runtime event dispatching, MPE per-note modulation, and automation curve evaluation.

mod clip_staging;
mod step_locks;

use alloc::string::String;

use audio_engine::{
    commands::AudioCommand,
    data_model::{MidiEvent, TimedMidiEvent},
    graph::{GraphMessage, LoopMode, NodeId},
};
use hashbrown::HashMap;
pub(crate) use step_locks::{PORT_SAMPLER_PITCH_OFFSET, StepLockIssue};

use super::{
    AudioRuntime,
    mpe_allocator::{MPE_DEFAULT_BEND_RANGE_SEMITONES, MPE_MASTER_CHANNEL},
};
use crate::{
    audio_engine_bridge::resolve_canonical_module,
    theory::{parse_drum_or_fallback, parse_note},
    types::constants::{
        EVENT_AUTOMATE, EVENT_NOTE_GLIDE, EVENT_NOTE_OFF, EVENT_NOTE_ON, EVENT_SIDECHAIN,
        MODULE_DRUM_MACHINE, MODULE_SAMPLER, PARAM_BEND, PARAM_END_BEAT, PARAM_FROM, PARAM_NOTE,
        PARAM_PRESSURE, PARAM_START_BEAT, PARAM_TIMBRE, PARAM_TO, PARAM_TYPE, PARAM_VELOCITY,
    },
};

/// Active continuous per-voice MPE pitch-bend glide trajectory.
#[derive(Debug, Clone)]
pub struct ActiveNoteGlide {
    /// Target audio engine node ID.
    pub node_id: NodeId,
    /// Assigned MPE member channel (`1..=14`).
    pub channel: u8,
    /// Original MIDI note number that triggered `NoteOn` on `channel`.
    pub base_midi: f32,
    /// Starting pitch in MIDI note units for this glide segment.
    pub from_midi: f32,
    /// Destination pitch in MIDI note units for this glide segment.
    pub to_midi: f32,
    /// Start beat of this glide segment.
    pub start_beat: f64,
    /// End beat of this glide segment.
    pub end_beat: f64,
    /// Whether the final destination pitch-bend value (`progress == 1.0`) has been emitted.
    pub completed: bool,
}

/// MIDI CC 74 (MPE Timbre / Brightness controller number).
const MIDI_CC_MPE_TIMBRE: u8 = 74;

#[inline]
#[must_use]
const fn node_id_key(node_id: NodeId) -> usize {
    node_id.0.as_u128() as usize
}

/// Evaluates whether a JSON parameter value enables sampler slice reversal (`true`, `1`, `"true"`).
#[must_use]
fn is_truthy_reverse_flag(val: &serde_json::Value) -> bool {
    val.as_bool() == Some(true)
        || val.as_f64().is_some_and(|f| f.abs() > 0.5)
        || val
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("true") || s.trim() == "1")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RtEventKind {
    NoteOn,
    NoteGlide,
    ChordOn,
    NoteOff,
    ChordOff,
    Automate,
    Sidechain,
    LoadVoicePhrase,
    Other,
}

fn classify_rt_event_kind(raw: &str) -> RtEventKind {
    if raw == EVENT_NOTE_ON {
        RtEventKind::NoteOn
    } else if raw == EVENT_NOTE_GLIDE {
        RtEventKind::NoteGlide
    } else if raw == "play_chord" || raw == "chords" {
        RtEventKind::ChordOn
    } else if raw == EVENT_NOTE_OFF {
        RtEventKind::NoteOff
    } else if raw == "chord_off" {
        RtEventKind::ChordOff
    } else if raw == EVENT_AUTOMATE {
        RtEventKind::Automate
    } else if raw == EVENT_SIDECHAIN {
        RtEventKind::Sidechain
    } else if raw == "load_voice_phrase" {
        RtEventKind::LoadVoicePhrase
    } else {
        RtEventKind::Other
    }
}

fn empty_scheduled_event_sentinel(time_in_beats: f64) -> crate::types::ScheduledEvent {
    crate::types::ScheduledEvent {
        time_in_beats,
        target_id: alloc::string::String::new(),
        event_type: alloc::string::String::new(),
        params: hashbrown::HashMap::new(),
        source_spans: alloc::vec::Vec::new(),
    }
}

fn resolve_fast_canonical_module(raw: &str) -> alloc::borrow::Cow<'static, str> {
    match raw {
        "Sampler" | "Sample" | "Audio" | "AudioClip" => {
            alloc::borrow::Cow::Borrowed(MODULE_SAMPLER)
        }
        "DrumMachine" | "Drum" | "Kick" | "Snare" | "Clap" | "HiHat" | "DrumRack" => {
            alloc::borrow::Cow::Borrowed(MODULE_DRUM_MACHINE)
        }
        "PolySynth" => alloc::borrow::Cow::Borrowed("PolySynth"),
        "Synth" => alloc::borrow::Cow::Borrowed("Synth"),
        "Saw" => alloc::borrow::Cow::Borrowed("Saw"),
        "Sine" => alloc::borrow::Cow::Borrowed("Sine"),
        "Square" => alloc::borrow::Cow::Borrowed("Square"),
        "Triangle" => alloc::borrow::Cow::Borrowed("Triangle"),
        "Pulse" => alloc::borrow::Cow::Borrowed("Pulse"),
        "Sub" => alloc::borrow::Cow::Borrowed("Sub"),
        "BassSynth" => alloc::borrow::Cow::Borrowed("BassSynth"),
        "FmSynth" => alloc::borrow::Cow::Borrowed("FmSynth"),
        "Wavetable" => alloc::borrow::Cow::Borrowed("Wavetable"),
        "Additive" => alloc::borrow::Cow::Borrowed("Additive"),
        "ModalSynth" => alloc::borrow::Cow::Borrowed("ModalSynth"),
        "Waveguide" => alloc::borrow::Cow::Borrowed("Waveguide"),
        "Resonator" => alloc::borrow::Cow::Borrowed("Resonator"),
        "Oscillator" | "Osc" => alloc::borrow::Cow::Borrowed("Oscillator"),
        "Granular" => alloc::borrow::Cow::Borrowed("Granular"),
        "Noise" => alloc::borrow::Cow::Borrowed("Noise"),
        other => alloc::borrow::Cow::Owned(resolve_canonical_module(other)),
    }
}

impl AudioRuntime {
    #[inline]
    pub(crate) fn with_sorted_event_zero_alloc<F>(&mut self, event_idx: usize, f: F)
    where
        F: FnOnce(&mut Self, &mut crate::types::ScheduledEvent),
    {
        let Some(slot) = self.sorted_events.get_mut(event_idx) else {
            return;
        };
        let beat = slot.time_in_beats;
        let mut ev = core::mem::replace(slot, empty_scheduled_event_sentinel(beat));
        f(self, &mut ev);
        if let Some(restore_slot) = self.sorted_events.get_mut(event_idx)
            && restore_slot.event_type.is_empty()
            && restore_slot.target_id.is_empty()
        {
            *restore_slot = ev;
        }
    }

    /// Dispatches all scheduled events whose time falls within the current block.
    ///
    /// Processes `NoteOn`, `NoteGlide`, `NoteOff`, chord, automation, and sidechain events
    /// by converting them to audio engine MIDI and parameter commands without heap allocation.
    pub(crate) fn dispatch_events(
        &mut self,
        block_end_beat: f64,
        beats_per_sec: f64,
        frames: usize,
    ) {
        while self.next_event_idx < self.sorted_events.len() {
            let ev_time = self.sorted_events[self.next_event_idx].time_in_beats;
            if ev_time > block_end_beat {
                break;
            }

            let raw_sample_offset = (((ev_time - self.current_beat).max(0.0) / beats_per_sec)
                * f64::from(self.sample_rate))
            .round();
            if raw_sample_offset >= frames as f64 {
                break;
            }
            let sample_offset = raw_sample_offset.max(0.0) as u32;

            let kind = classify_rt_event_kind(&self.sorted_events[self.next_event_idx].event_type);
            match kind {
                RtEventKind::NoteOn => self.dispatch_note_on(sample_offset),
                RtEventKind::NoteGlide => self.dispatch_note_glide(sample_offset),
                RtEventKind::ChordOn => self.dispatch_chord_on(sample_offset),
                RtEventKind::NoteOff => self.dispatch_note_off(sample_offset),
                RtEventKind::ChordOff => self.dispatch_chord_off(sample_offset),
                RtEventKind::Automate => self.dispatch_automate_event(sample_offset),
                RtEventKind::Sidechain => self.dispatch_sidechain_event(),
                RtEventKind::LoadVoicePhrase => self.dispatch_load_voice_phrase(sample_offset),
                RtEventKind::Other => {}
            }

            self.next_event_idx += 1;
        }
    }

    /// Flushes `NoteOff` and `chord_off` events scheduled up to `loop_end` and releases any
    /// still-active MPE member channels when wrapping from `loop_end` back to `loop_start`.
    pub(crate) fn flush_loop_boundary_note_offs(&mut self, loop_end: f64) {
        const MAX_MIDI_NOTE: u8 = 127;
        while self.next_event_idx < self.sorted_events.len() {
            let ev_time = self.sorted_events[self.next_event_idx].time_in_beats;
            if ev_time > loop_end + 1e-4 {
                break;
            }
            match classify_rt_event_kind(&self.sorted_events[self.next_event_idx].event_type) {
                RtEventKind::NoteOff => self.dispatch_note_off(0),
                RtEventKind::ChordOff => self.dispatch_chord_off(0),
                _ => {}
            }
            self.next_event_idx += 1;
        }

        let sender = self.context.command_sender();
        for &node_id in self.name_to_node_id.values() {
            let key = node_id_key(node_id);
            for note in 0..=MAX_MIDI_NOTE {
                while let Some((channel, base_midi_note)) =
                    self.mpe_allocator.release_channel(key, note)
                {
                    let midi_event = TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOff {
                            channel,
                            note: base_midi_note,
                            velocity: 0.0,
                        },
                    };
                    send_audio_command!(
                        sender,
                        AudioCommand::InjectMidiEvent(node_id, midi_event),
                        "process_block:LoopBoundaryNoteOff"
                    );
                }
            }
        }
        let orphaned = self.mpe_allocator.drain_active_channels();
        debug_assert!(
            orphaned.is_empty() || !self.context.state.realtime_safety_checks,
            "Active nodes must release MPE channels in-place with zero RT allocations"
        );
        self.active_glides.clear();
        for until in self.voice_phrase_active_until_beat.values_mut() {
            *until = -1.0;
        }
        for st in self.voice_node_runtime_state.values_mut() {
            st.window_start_beat = -1.0;
            st.pending_seek_phrase_anchor = None;
        }
        for cur in self.voice_syllable_cursors.values_mut() {
            *cur = 0;
        }
    }

    /// Dispatches a `NoteOn` event with MPE per-note channel allocation and parameter locks.
    pub(crate) fn dispatch_note_on(&mut self, sample_offset: u32) {
        let idx = self.next_event_idx;
        self.with_sorted_event_zero_alloc(idx, |rt, ev| {
            rt.dispatch_note_on_event(ev, sample_offset, None);
        });
    }

    /// Re-dispatches a spanning `NoteOn` event at `seek_beat`, advancing any `Audio()` / `Sampler`
    /// clip's `sample_start` offset by `(seek_beat - ev.time_in_beats)` plus its `from:` offset.
    pub(crate) fn dispatch_note_on_with_seek_offset(&mut self, event_idx: usize, seek_beat: f64) {
        self.with_sorted_event_zero_alloc(event_idx, |rt, ev| {
            let elapsed = (seek_beat - ev.time_in_beats).max(0.0);
            rt.dispatch_note_on_event(ev, 0, (elapsed > 1.0e-6).then_some(elapsed));
        });
    }

    fn dispatch_note_on_event(
        &mut self,
        ev: &crate::types::ScheduledEvent,
        sample_offset: u32,
        seek_elapsed_beats: Option<f64>,
    ) {
        const SECONDS_PER_MINUTE: f64 = 60.0;
        const SEMITONES_PER_OCTAVE: f64 = 12.0;
        const UNITY_RATE_EPS: f64 = 1.0e-4;
        let vel = ev
            .params
            .get(PARAM_VELOCITY)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.8) as f32;
        let Some(&node_id) = self.name_to_node_id.get(&ev.target_id) else {
            return;
        };

        let (midi_num, exact_midi) = self.resolve_event_midi_note(&ev.target_id, &ev.params);
        let canonical_cow = self
            .current_graph
            .as_ref()
            .and_then(|g| g.nodes.get(&ev.target_id))
            .map_or(alloc::borrow::Cow::Borrowed(""), |n| {
                resolve_fast_canonical_module(&n.module_type)
            });
        let canonical: &str = canonical_cow.as_ref();

        let mut seek_cc_offset: Option<f32> = None;
        let mut preloaded_clip_note: Option<u8> = None;
        let mut clip_sample_meta: Option<(f64, f32)> = None;
        let has_per_voice_clip_env = canonical == MODULE_SAMPLER
            && !ev.params.contains_key("slice_index")
            && (ev
                .params
                .get("clip_env_active")
                .and_then(serde_json::Value::as_bool)
                == Some(true)
                || ev.params.contains_key("warp_markers"));

        // Sampler slice reverse, one-shot reverse, mid-clip seek offset & per-clip switching.
        if canonical == MODULE_SAMPLER {
            if !ev.params.contains_key("slice_index")
                && let Some(ev_sample) = ev.params.get("sample").and_then(serde_json::Value::as_str)
            {
                if let Some(slot) = self.lookup_sampler_clip_zone_slot(node_id, ev_sample) {
                    preloaded_clip_note = Some(slot.note_slot);
                    clip_sample_meta = Some((slot.duration_secs, slot.sample_rate));
                } else {
                    self.reload_sampler_clip_if_changed(node_id, ev_sample);
                    clip_sample_meta = self.sampler_clip_meta.get(node_id).map(|m| {
                        let sr = self
                            .lookup_pre_resolved_sample(ev_sample)
                            .map_or(self.sample_rate, |p| p.sample_rate);
                        (m.duration_secs, sr)
                    });
                }
            }
            let node_reverse = self
                .current_graph
                .as_ref()
                .and_then(|g| g.nodes.get(&ev.target_id))
                .and_then(|n| n.params.get("reverse"))
                .is_some_and(is_truthy_reverse_flag);
            let reverse = ev
                .params
                .get("reverse")
                .map_or(node_reverse, is_truthy_reverse_flag);
            let is_looped = ev
                .params
                .get("loop")
                .and_then(serde_json::Value::as_f64)
                .is_some_and(|l| l > 0.0);
            if !has_per_voice_clip_env {
                let reverse_one_shot_val = if reverse && !is_looped {
                    1.0_f32
                } else {
                    0.0_f32
                };
                send_audio_command!(
                    self.context.command_sender(),
                    AudioCommand::UpdateParam(
                        node_id,
                        alloc::borrow::Cow::Borrowed("reverse_one_shot"),
                        reverse_one_shot_val,
                    ),
                    "process_block:SetReverseOneShot"
                );
                let mode = if reverse {
                    LoopMode::Reverse
                } else if is_looped {
                    LoopMode::Forward
                } else {
                    LoopMode::Off
                };
                send_audio_command!(
                    self.context.command_sender(),
                    AudioCommand::SendNodeMessage(node_id, GraphMessage::SetLoopMode(mode)),
                    "process_block:SetLoopMode"
                );
            }

            let base_offset = ev
                .params
                .get("offset")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0)
                .max(0.0);
            let total_offset_beats = base_offset + seek_elapsed_beats.unwrap_or(0.0).max(0.0);
            if !has_per_voice_clip_env
                && (seek_elapsed_beats.is_some()
                    || (preloaded_clip_note.is_some() && base_offset > 1.0e-6))
                && !ev.params.contains_key("slice_index")
                && !ev
                    .params
                    .contains_key(crate::types::constants::PARAM_SAMPLE_OFFSET)
                && ev.params.contains_key("sample")
                && let Some((dur_secs, _)) = clip_sample_meta
                && dur_secs > 1.0e-6
            {
                let warp_mode = ev
                    .params
                    .get("warp")
                    .and_then(serde_json::Value::as_str)
                    .map_or(
                        crate::evaluator::audio_tracks::WarpMode::Off,
                        crate::evaluator::audio_tracks::WarpMode::parse,
                    );
                let playback_rate = ev
                    .params
                    .get("playback_rate")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0);
                let pitch_st = ev
                    .params
                    .get("pitch")
                    .and_then(|v| {
                        v.as_f64().or_else(|| {
                            v.as_str()
                                .and_then(crate::evaluator::audio_tracks::parse_pitch_semitones)
                        })
                    })
                    .unwrap_or(0.0);
                let is_stretched = warp_mode != crate::evaluator::audio_tracks::WarpMode::Off
                    && ((playback_rate - 1.0).abs() > UNITY_RATE_EPS
                        || pitch_st.abs() > UNITY_RATE_EPS);
                let effective_rate = if is_stretched {
                    playback_rate
                } else {
                    playback_rate * libm::exp2(pitch_st / SEMITONES_PER_OCTAVE)
                };
                let offset_secs =
                    total_offset_beats * (SECONDS_PER_MINUTE / self.bpm.max(1.0)) * effective_rate;
                let mut norm = offset_secs / dur_secs;
                if norm >= 1.0 - 1.0e-5 {
                    if is_looped {
                        norm %= 1.0;
                    } else {
                        return;
                    }
                }
                seek_cc_offset = Some(norm.clamp(0.0, 1.0) as f32);
            }
        }

        // Apply or restore per-step node parameter locks prior to triggering the note (skipped when
        // per-voice clip staging isolates overlapping voices on independent MPE channels).
        if !has_per_voice_clip_env {
            let mut filtered_params;
            let lock_params = if seek_cc_offset.is_some() && ev.params.contains_key("offset") {
                filtered_params = ev.params.clone();
                filtered_params.remove("offset");
                &filtered_params
            } else {
                &ev.params
            };
            self.apply_step_parameter_locks(
                &ev.target_id,
                node_id,
                canonical,
                preloaded_clip_note.unwrap_or(midi_num),
                lock_params,
            );
        }

        let mut pl_buf = [(NodeId::default(), 0_u8);
            super::voice_and_pitch_lock::MAX_DOWNSTREAM_PITCH_LOCKS_STACK];
        let pl_len = self.copy_downstream_pitch_locks_stack(&ev.target_id, &mut pl_buf);
        let downstream_pitch_locks = &pl_buf[..pl_len];
        let has_melody_pitch_lock = downstream_pitch_locks
            .iter()
            .any(|&(_, mode)| mode == super::voice_and_pitch_lock::PITCH_LOCK_MODE_MELODY);

        if self.try_dispatch_voice_phrase_legato_note_on(
            (&ev.target_id, node_id),
            downstream_pitch_locks,
            has_melody_pitch_lock,
            (midi_num, exact_midi, vel),
            (ev.time_in_beats, sample_offset),
        ) {
            return;
        }

        let effective_sampler_note = if let Some((slice_count, voice_base_midi)) =
            self.voice_node_slice_info(&ev.target_id)
        {
            self.sync_voice_reference_pitch_to_pitch_locks(downstream_pitch_locks, voice_base_midi);
            let pitch_offset = if has_melody_pitch_lock {
                0.0
            } else {
                exact_midi - voice_base_midi
            };
            self.set_voice_sampler_pitch_offset(node_id, pitch_offset);
            self.advance_voice_syllable_note(node_id, slice_count)
        } else if let Some(slot_note) = preloaded_clip_note {
            slot_note
        } else {
            midi_num
        };

        if has_melody_pitch_lock {
            self.forward_note_on_to_pitch_locks(
                downstream_pitch_locks,
                midi_num,
                exact_midi,
                vel,
                ev.time_in_beats,
                sample_offset,
            );
        }

        // Allocate an MPE member channel (1..=14) for polyphonic per-note expression.
        let channel = if canonical == MODULE_DRUM_MACHINE {
            MPE_MASTER_CHANNEL
        } else {
            self.mpe_allocator.allocate_channel(
                node_id_key(node_id),
                effective_sampler_note,
                ev.time_in_beats,
            )
        };

        if has_per_voice_clip_env
            && !self.stage_per_voice_sampler_clip(
                node_id,
                channel,
                ev,
                seek_elapsed_beats.unwrap_or(0.0),
                clip_sample_meta,
            )
        {
            return;
        }

        let sender = self.context.command_sender();
        if canonical == "Oscillator" {
            let tuned_hz = self.active_tuning.as_ref().map_or_else(
                || audio_engine::theory::midi_to_freq(f64::from(exact_midi)) as f32,
                |t| t.note_to_freq_f32(exact_midi),
            );
            send_audio_command!(
                sender,
                AudioCommand::UpdateParam(node_id, alloc::borrow::Cow::Borrowed("freq"), tuned_hz),
                "process_block:OscillatorNoteOnFreq"
            );
        }
        if let Some(norm_offset) = seek_cc_offset {
            send_audio_command!(
                sender,
                AudioCommand::InjectMidiEvent(
                    node_id,
                    TimedMidiEvent {
                        timing: sample_offset,
                        event: MidiEvent::ControlChange {
                            channel,
                            controller: audio_engine::modules::sequencer::engine::SequencerEngine::CC_SAMPLE_START_OFFSET,
                            value: norm_offset,
                        },
                    },
                ),
                "process_block:NoteOnSampleOffset"
            );
        }
        send_audio_command!(
            sender,
            AudioCommand::InjectMidiEvent(
                node_id,
                TimedMidiEvent {
                    timing: sample_offset,
                    event: MidiEvent::NoteOn {
                        channel,
                        note: effective_sampler_note,
                        velocity: vel,
                    },
                },
            ),
            "process_block:NoteOn"
        );

        // Compute initial MPE pitch-bend from microtonal fractional note offset + explicit `bend`.
        let fractional_semitones = exact_midi - f32::from(midi_num);
        let explicit_bend = ev
            .params
            .get(PARAM_BEND)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0) as f32;
        let initial_bend_norm = ((explicit_bend + fractional_semitones)
            / MPE_DEFAULT_BEND_RANGE_SEMITONES)
            .clamp(-1.0, 1.0);
        if channel != MPE_MASTER_CHANNEL {
            send_audio_command!(
                sender,
                AudioCommand::InjectMidiEvent(
                    node_id,
                    TimedMidiEvent {
                        timing: sample_offset,
                        event: MidiEvent::PitchBend {
                            channel,
                            value: initial_bend_norm,
                        },
                    },
                ),
                "process_block:NoteOnBend"
            );
        }

        if let Some(timbre) = ev
            .params
            .get(PARAM_TIMBRE)
            .and_then(serde_json::Value::as_f64)
        {
            send_audio_command!(
                sender,
                AudioCommand::InjectMidiEvent(
                    node_id,
                    TimedMidiEvent {
                        timing: sample_offset,
                        event: MidiEvent::ControlChange {
                            channel,
                            controller: MIDI_CC_MPE_TIMBRE,
                            value: timbre.clamp(0.0, 1.0) as f32,
                        },
                    },
                ),
                "process_block:NoteOnTimbre"
            );
        }

        if let Some(pressure) = ev
            .params
            .get(PARAM_PRESSURE)
            .and_then(serde_json::Value::as_f64)
        {
            send_audio_command!(
                sender,
                AudioCommand::InjectMidiEvent(
                    node_id,
                    TimedMidiEvent {
                        timing: sample_offset,
                        event: MidiEvent::ChannelPressure {
                            channel,
                            pressure: pressure.clamp(0.0, 1.0) as f32,
                        },
                    },
                ),
                "process_block:NoteOnPressure"
            );
        }
    }

    fn resolve_glide_channel_and_base(
        &mut self,
        node_id: NodeId,
        from_midi: f32,
        from_note_u8: u8,
        to_note_u8: u8,
    ) -> (u8, f32) {
        if let Some(existing) = self
            .active_glides
            .iter()
            .rev()
            .find(|g| g.node_id == node_id && (g.to_midi - from_midi).abs() < 0.5)
        {
            (existing.channel, existing.base_midi)
        } else if let Some((ch, base_note)) =
            self.mpe_allocator
                .update_note(node_id_key(node_id), Some(from_note_u8), to_note_u8)
        {
            (ch, f32::from(base_note))
        } else {
            (1, from_midi)
        }
    }

    /// Dispatches a `NoteGlide` event, registering a continuous MPE `PitchBend` trajectory
    /// on the active legato voice's MPE channel without retriggering a new voice or allocating.
    pub(crate) fn dispatch_note_glide(&mut self, sample_offset: u32) {
        let idx = self.next_event_idx;
        self.with_sorted_event_zero_alloc(idx, |rt, ev| {
            let Some(&node_id) = rt.name_to_node_id.get(&ev.target_id) else {
                return;
            };
            let num_param = |key: &str| ev.params.get(key).and_then(serde_json::Value::as_f64);
            let from_midi = num_param(PARAM_FROM)
                .or_else(|| num_param(PARAM_NOTE))
                .unwrap_or(60.0) as f32;
            let to_midi = num_param(PARAM_TO)
                .or_else(|| num_param("target_note"))
                .or_else(|| num_param(PARAM_NOTE))
                .unwrap_or_else(|| f64::from(from_midi)) as f32;
            let start_beat = num_param(PARAM_START_BEAT).unwrap_or(ev.time_in_beats);
            let end_beat = num_param(PARAM_END_BEAT).unwrap_or(start_beat + 0.25);

            let from_note_u8 = from_midi.round().clamp(0.0, 127.0) as u8;
            let to_note_u8 = to_midi.round().clamp(0.0, 127.0) as u8;
            let (channel, base_midi) =
                rt.resolve_glide_channel_and_base(node_id, from_midi, from_note_u8, to_note_u8);

            let initial_semitones = from_midi - base_midi;
            let initial_bend =
                (initial_semitones / MPE_DEFAULT_BEND_RANGE_SEMITONES).clamp(-1.0, 1.0);
            send_audio_command!(
                rt.context.command_sender(),
                AudioCommand::InjectMidiEvent(
                    node_id,
                    TimedMidiEvent {
                        timing: sample_offset,
                        event: MidiEvent::PitchBend {
                            channel,
                            value: initial_bend,
                        },
                    },
                ),
                "process_block:NoteGlideStart"
            );

            rt.active_glides
                .retain(|g| !(g.node_id == node_id && g.channel == channel));
            rt.active_glides.push(ActiveNoteGlide {
                node_id,
                channel,
                base_midi,
                from_midi,
                to_midi,
                start_beat,
                end_beat,
                completed: false,
            });

            let mut pl_buf = [(NodeId::default(), 0_u8);
                super::voice_and_pitch_lock::MAX_DOWNSTREAM_PITCH_LOCKS_STACK];
            let pl_len = rt.copy_downstream_pitch_locks_stack(&ev.target_id, &mut pl_buf);
            for &(at_node_id, mode) in &pl_buf[..pl_len] {
                if mode == super::voice_and_pitch_lock::PITCH_LOCK_MODE_MELODY {
                    let (at_ch, at_base) = rt.resolve_glide_channel_and_base(
                        at_node_id,
                        from_midi,
                        from_note_u8,
                        to_note_u8,
                    );
                    rt.active_glides
                        .retain(|g| !(g.node_id == at_node_id && g.channel == at_ch));
                    rt.active_glides.push(ActiveNoteGlide {
                        node_id: at_node_id,
                        channel: at_ch,
                        base_midi: at_base,
                        from_midi,
                        to_midi,
                        start_beat,
                        end_beat,
                        completed: false,
                    });
                }
            }
        });
    }

    fn parse_chord_midis_stack<const N: usize>(
        notes: &[serde_json::Value],
        out: &mut [u8; N],
    ) -> usize {
        let count = notes.len().min(N);
        for (slot, n_val) in out.iter_mut().zip(notes.iter().take(count)) {
            *slot = if let Some(s) = n_val.as_str() {
                parse_note(s).map_or(60, |n| n.midi.round() as u8)
            } else {
                n_val.as_f64().map_or(60, |num| num.round() as u8)
            };
        }
        count
    }

    /// Dispatches a chord-on event, sending `NoteOn` for each note on its own MPE channel without heap allocation.
    pub(crate) fn dispatch_chord_on(&mut self, sample_offset: u32) {
        const MAX_STACK_CHORD_NOTES: usize = 32;
        let idx = self.next_event_idx;
        self.with_sorted_event_zero_alloc(idx, |rt, ev| {
            let vel = ev
                .params
                .get(PARAM_VELOCITY)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.8) as f32;
            if let Some(&node_id) = rt.name_to_node_id.get(&ev.target_id)
                && let Some(serde_json::Value::Array(notes)) = ev.params.get("notes")
            {
                let mut chord_buf = [60_u8; MAX_STACK_CHORD_NOTES];
                let chord_len = Self::parse_chord_midis_stack(notes, &mut chord_buf);
                let chord_midis = &chord_buf[..chord_len];
                let canonical_cow = rt
                    .current_graph
                    .as_ref()
                    .and_then(|g| g.nodes.get(&ev.target_id))
                    .map_or(alloc::borrow::Cow::Borrowed(""), |n| {
                        resolve_fast_canonical_module(&n.module_type)
                    });
                let first_midi = chord_midis.first().copied().unwrap_or(60);
                rt.apply_step_parameter_locks(
                    &ev.target_id,
                    node_id,
                    canonical_cow.as_ref(),
                    first_midi,
                    &ev.params,
                );

                let mut pl_buf = [(NodeId::default(), 0_u8);
                    super::voice_and_pitch_lock::MAX_DOWNSTREAM_PITCH_LOCKS_STACK];
                let pl_len = rt.copy_downstream_pitch_locks_stack(&ev.target_id, &mut pl_buf);
                let downstream_pitch_locks = &pl_buf[..pl_len];
                if !downstream_pitch_locks.is_empty() {
                    rt.forward_chord_on_to_pitch_locks(
                        downstream_pitch_locks,
                        chord_midis,
                        vel,
                        ev.time_in_beats,
                        sample_offset,
                    );
                }

                if let Some((slice_count, voice_base_midi)) =
                    rt.voice_node_slice_info(&ev.target_id)
                {
                    rt.sync_voice_reference_pitch_to_pitch_locks(
                        downstream_pitch_locks,
                        voice_base_midi,
                    );
                    if !downstream_pitch_locks.is_empty() || slice_count > 1 {
                        let pitch_offset = if downstream_pitch_locks.is_empty() {
                            f32::from(first_midi) - voice_base_midi
                        } else {
                            0.0
                        };
                        rt.set_voice_sampler_pitch_offset(node_id, pitch_offset);
                        let sampler_note = rt.advance_voice_syllable_note(node_id, slice_count);
                        let channel = rt.mpe_allocator.allocate_channel(
                            node_id_key(node_id),
                            sampler_note,
                            ev.time_in_beats,
                        );
                        send_audio_command!(
                            rt.context.command_sender(),
                            AudioCommand::InjectMidiEvent(
                                node_id,
                                TimedMidiEvent {
                                    timing: sample_offset,
                                    event: MidiEvent::NoteOn {
                                        channel,
                                        note: sampler_note,
                                        velocity: vel,
                                    },
                                },
                            ),
                            "process_block:VoiceChordOn"
                        );
                        return;
                    }
                    rt.set_voice_sampler_pitch_offset(node_id, 60.0 - voice_base_midi);
                }

                let explicit_bend = ev
                    .params
                    .get(PARAM_BEND)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0) as f32;
                let chord_bend =
                    (explicit_bend / MPE_DEFAULT_BEND_RANGE_SEMITONES).clamp(-1.0, 1.0);
                let timbre_opt = ev
                    .params
                    .get(PARAM_TIMBRE)
                    .and_then(serde_json::Value::as_f64);
                let pressure_opt = ev
                    .params
                    .get(PARAM_PRESSURE)
                    .and_then(serde_json::Value::as_f64);
                for &midi_num in chord_midis {
                    let channel = rt.mpe_allocator.allocate_channel(
                        node_id_key(node_id),
                        midi_num,
                        ev.time_in_beats,
                    );
                    rt.emit_chord_note_midi_events(
                        node_id,
                        sample_offset,
                        (channel, midi_num, vel, chord_bend),
                        (timbre_opt, pressure_opt),
                    );
                }
            }
        });
    }

    fn emit_chord_note_midi_events(
        &self,
        node_id: NodeId,
        sample_offset: u32,
        (channel, midi_num, vel, chord_bend): (u8, u8, f32, f32),
        (timbre_opt, pressure_opt): (Option<f64>, Option<f64>),
    ) {
        let sender = self.context.command_sender();
        send_audio_command!(
            sender,
            AudioCommand::InjectMidiEvent(
                node_id,
                TimedMidiEvent {
                    timing: sample_offset,
                    event: MidiEvent::NoteOn {
                        channel,
                        note: midi_num,
                        velocity: vel,
                    },
                },
            ),
            "process_block:ChordOn"
        );
        send_audio_command!(
            sender,
            AudioCommand::InjectMidiEvent(
                node_id,
                TimedMidiEvent {
                    timing: sample_offset,
                    event: MidiEvent::PitchBend {
                        channel,
                        value: chord_bend,
                    },
                },
            ),
            "process_block:ChordBend"
        );
        if let Some(timbre) = timbre_opt {
            send_audio_command!(
                sender,
                AudioCommand::InjectMidiEvent(
                    node_id,
                    TimedMidiEvent {
                        timing: sample_offset,
                        event: MidiEvent::ControlChange {
                            channel,
                            controller: MIDI_CC_MPE_TIMBRE,
                            value: timbre.clamp(0.0, 1.0) as f32,
                        },
                    },
                ),
                "process_block:ChordTimbre"
            );
        }
        if let Some(pressure) = pressure_opt {
            send_audio_command!(
                sender,
                AudioCommand::InjectMidiEvent(
                    node_id,
                    TimedMidiEvent {
                        timing: sample_offset,
                        event: MidiEvent::ChannelPressure {
                            channel,
                            pressure: pressure.clamp(0.0, 1.0) as f32,
                        },
                    },
                ),
                "process_block:ChordPressure"
            );
        }
    }

    /// Dispatches a `NoteOff` event, releasing the MPE channel assigned to the note without heap allocation.
    pub(crate) fn dispatch_note_off(&mut self, sample_offset: u32) {
        let idx = self.next_event_idx;
        self.with_sorted_event_zero_alloc(idx, |rt, ev| {
            let Some(&node_id) = rt.name_to_node_id.get(&ev.target_id) else {
                return;
            };
            let (midi_num, _) = rt.resolve_event_midi_note(&ev.target_id, &ev.params);
            let mut pl_buf = [(NodeId::default(), 0_u8);
                super::voice_and_pitch_lock::MAX_DOWNSTREAM_PITCH_LOCKS_STACK];
            let pl_len = rt.copy_downstream_pitch_locks_stack(&ev.target_id, &mut pl_buf);
            let downstream_pitch_locks = &pl_buf[..pl_len];
            if !downstream_pitch_locks.is_empty() {
                rt.forward_note_off_to_pitch_locks(downstream_pitch_locks, midi_num, sample_offset);
            }
            if rt.try_dispatch_voice_phrase_legato_note_off(
                &ev.target_id,
                node_id,
                ev.time_in_beats,
                sample_offset,
            ) {
                return;
            }
            let preloaded_off_note = if ev.params.contains_key("slice_index") {
                None
            } else {
                ev.params
                    .get("sample")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|s| rt.lookup_sampler_clip_zone_slot(node_id, s))
                    .map(|slot| slot.note_slot)
            };
            let effective_sampler_note =
                if let Some((slice_count, _)) = rt.voice_node_slice_info(&ev.target_id) {
                    rt.last_voice_syllable_note(node_id, slice_count)
                } else if let Some(slot_note) = preloaded_off_note {
                    slot_note
                } else {
                    midi_num
                };
            let (channel, note_for_off) = rt
                .mpe_allocator
                .release_channel(node_id_key(node_id), effective_sampler_note)
                .unwrap_or((MPE_MASTER_CHANNEL, effective_sampler_note));

            rt.active_glides
                .retain(|g| !(g.node_id == node_id && g.channel == channel));

            let midi_event = TimedMidiEvent {
                timing: sample_offset,
                event: MidiEvent::NoteOff {
                    channel,
                    note: note_for_off,
                    velocity: 0.0,
                },
            };
            send_audio_command!(
                rt.context.command_sender(),
                AudioCommand::InjectMidiEvent(node_id, midi_event),
                "process_block:NoteOff"
            );
        });
    }

    /// Dispatches a chord-off event, sending `NoteOff` for each note in the chord without heap allocation.
    pub(crate) fn dispatch_chord_off(&mut self, sample_offset: u32) {
        const MAX_STACK_CHORD_NOTES: usize = 32;
        let idx = self.next_event_idx;
        self.with_sorted_event_zero_alloc(idx, |rt, ev| {
            if let Some(&node_id) = rt.name_to_node_id.get(&ev.target_id)
                && let Some(serde_json::Value::Array(notes)) = ev.params.get("notes")
            {
                let mut chord_buf = [60_u8; MAX_STACK_CHORD_NOTES];
                let chord_len = Self::parse_chord_midis_stack(notes, &mut chord_buf);
                let chord_midis = &chord_buf[..chord_len];
                let mut pl_buf = [(NodeId::default(), 0_u8);
                    super::voice_and_pitch_lock::MAX_DOWNSTREAM_PITCH_LOCKS_STACK];
                let pl_len = rt.copy_downstream_pitch_locks_stack(&ev.target_id, &mut pl_buf);
                let downstream_pitch_locks = &pl_buf[..pl_len];
                if !downstream_pitch_locks.is_empty() {
                    rt.forward_chord_off_to_pitch_locks(
                        downstream_pitch_locks,
                        chord_midis,
                        sample_offset,
                    );
                }
                if let Some((slice_count, _)) = rt.voice_node_slice_info(&ev.target_id)
                    && (!downstream_pitch_locks.is_empty() || slice_count > 1)
                {
                    let sampler_note = rt.last_voice_syllable_note(node_id, slice_count);
                    let channel = rt
                        .mpe_allocator
                        .release_channel(node_id_key(node_id), sampler_note)
                        .map_or(MPE_MASTER_CHANNEL, |(ch, _)| ch);
                    send_audio_command!(
                        rt.context.command_sender(),
                        AudioCommand::InjectMidiEvent(
                            node_id,
                            TimedMidiEvent {
                                timing: sample_offset,
                                event: MidiEvent::NoteOff {
                                    channel,
                                    note: sampler_note,
                                    velocity: 0.0,
                                },
                            },
                        ),
                        "process_block:VoiceChordOff"
                    );
                    return;
                }
                let sender = rt.context.command_sender();
                for &midi_num in chord_midis {
                    let channel = rt
                        .mpe_allocator
                        .release_channel(node_id_key(node_id), midi_num)
                        .map_or(MPE_MASTER_CHANNEL, |(ch, _)| ch);
                    let midi_event = TimedMidiEvent {
                        timing: sample_offset,
                        event: MidiEvent::NoteOff {
                            channel,
                            note: midi_num,
                            velocity: 0.0,
                        },
                    };
                    send_audio_command!(
                        sender,
                        AudioCommand::InjectMidiEvent(node_id, midi_event),
                        "process_block:ChordOff"
                    );
                }
            }
        });
    }

    pub(super) fn tuning_semitone_offset(&self) -> f32 {
        let a4_hz = self
            .current_graph
            .as_ref()
            .map_or(440.0, crate::types::CompiledGraph::tuning_a4_hz);
        if (a4_hz - 440.0).abs() <= 1e-6 || a4_hz <= 0.0 {
            0.0
        } else {
            (12.0 * libm::log2(a4_hz / 440.0)) as f32
        }
    }

    pub(super) fn resolve_event_midi_note(
        &self,
        target_id: &str,
        params: &HashMap<String, serde_json::Value>,
    ) -> (u8, f32) {
        let (base_u8, exact_f32) =
            if let Some(n_str) = params.get(PARAM_NOTE).and_then(serde_json::Value::as_str) {
                if let Some(n) = parse_note(n_str) {
                    (n.midi.round() as u8, n.midi as f32)
                } else {
                    let d = parse_drum_or_fallback(n_str);
                    (d, f32::from(d))
                }
            } else if let Some(n_num) = params.get(PARAM_NOTE).and_then(serde_json::Value::as_f64) {
                (n_num.round().clamp(0.0, 127.0) as u8, n_num as f32)
            } else {
                (60, 60.0)
            };

        if base_u8 == 36
            && let Some(g) = &self.current_graph
            && let Some(n) = g.nodes.get(target_id)
            && resolve_fast_canonical_module(&n.module_type).as_ref() == MODULE_DRUM_MACHINE
            && let Some(type_str) = n.params.get(PARAM_TYPE).and_then(serde_json::Value::as_str)
            && let Some(d) = crate::theory::drum_voice_note(type_str)
        {
            (d, f32::from(d))
        } else {
            (base_u8, exact_f32)
        }
    }
}
