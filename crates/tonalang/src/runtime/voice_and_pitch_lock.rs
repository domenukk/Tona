//! Runtime syllable stepping for `Voice(...)` nodes and MIDI forwarding to `PitchLock` processors.

use alloc::{borrow::Cow, string::String, vec, vec::Vec};

use audio_engine::{
    commands::AudioCommand,
    data_model::{MidiEvent, TimedMidiEvent},
    graph::NodeId,
};
use hashbrown::HashSet;

use super::{
    AudioRuntime, SAMPLER_SLICE_BASE_NOTE,
    events::PORT_SAMPLER_PITCH_OFFSET,
    mpe_allocator::{MPE_DEFAULT_BEND_RANGE_SEMITONES, MPE_MASTER_CHANNEL},
};
use crate::{audio_engine_bridge::resolve_canonical_module, types::constants::PARAM_SLICE_COUNT};

/// `PitchLock` mode index for `#scale` (diatonic scale pitch correction).
pub const PITCH_LOCK_MODE_SCALE: u8 = 0;
/// `PitchLock` mode index for `#melody` (MIDI-locked monophonic pitch correction).
pub const PITCH_LOCK_MODE_MELODY: u8 = 1;
/// `PitchLock` mode index for `#chord` (4-voice polyphonic chord harmonizer).
pub const PITCH_LOCK_MODE_CHORD: u8 = 2;
/// Maximum downstream `PitchLock` nodes copied onto the RT stack without heap allocation.
pub const MAX_DOWNSTREAM_PITCH_LOCKS_STACK: usize = 8;

/// Background vocal synthesis payload for non-blocking live lyric hot-swapping.
#[derive(Debug, Clone)]
pub struct PendingVoiceRender {
    pub node_name: String,
    pub node_id: NodeId,
    pub sample_name: String,
    pub sample_buffer: super::SampleBuffer,
    pub base_midi: u8,
    pub duration_secs: f64,
    pub phrase_legato: bool,
    pub slice_count: usize,
    pub lyrics: String,
}

#[inline]
pub(crate) const fn node_id_key(node_id: NodeId) -> usize {
    node_id.0.as_u128() as usize
}

impl AudioRuntime {
    /// Returns `Some((duration_secs, base_midi))` when `target_id` is a `Voice(...)` node
    /// operating in continuous unbroken phrase legato mode (`voice_phrase_legato == true`).
    #[must_use]
    pub(crate) fn voice_node_phrase_legato_info(&self, target_id: &str) -> Option<(f64, f32)> {
        if let Some(&nid) = self.name_to_node_id.get(target_id)
            && let Some(st) = self.voice_node_runtime_state.get(&nid)
        {
            return st.phrase_legato.then_some((st.duration_secs, st.base_midi));
        }
        let graph = self.current_graph.as_ref()?;
        let node = graph.nodes.get(target_id)?;
        let is_legato = node
            .params
            .get("voice_phrase_legato")
            .and_then(serde_json::Value::as_bool)
            .is_some_and(|flag| flag);
        if !is_legato {
            return None;
        }
        let dur_secs = node
            .params
            .get("voice_duration_secs")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(2.0)
            .max(0.1);
        let base_midi = node
            .params
            .get("voice_base_midi")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(60.0) as f32;
        Some((dur_secs, base_midi))
    }

    /// Returns `Some((slice_count, base_midi))` when `target_id` is a `Voice(...)` node
    /// with syllable-sliced playback enabled (`voice_syllables == true`).
    #[must_use]
    pub(crate) fn voice_node_slice_info(&self, target_id: &str) -> Option<(usize, f32)> {
        if let Some(&nid) = self.name_to_node_id.get(target_id)
            && let Some(st) = self.voice_node_runtime_state.get(&nid)
        {
            return (st.voice_syllables && !st.phrase_legato)
                .then_some((st.slice_count.max(1), st.base_midi));
        }
        let graph = self.current_graph.as_ref()?;
        let node = graph.nodes.get(target_id)?;
        let is_voice = node
            .params
            .get("voice_syllables")
            .and_then(serde_json::Value::as_bool)
            .is_some_and(|flag| flag);
        if !is_voice {
            return None;
        }
        let slice_count = node
            .params
            .get(PARAM_SLICE_COUNT)
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_f64().map(|f| f.round().max(1.0) as u64))
            })
            .unwrap_or(1)
            .max(1) as usize;
        let base_midi = node
            .params
            .get("voice_base_midi")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(60.0) as f32;
        Some((slice_count, base_midi))
    }

    /// Steps the syllable slice cursor for `node_id` and returns the corresponding
    /// `Sampler` slice MIDI note (`SAMPLER_SLICE_BASE_NOTE + slice_idx`).
    pub(crate) fn advance_voice_syllable_note(
        &mut self,
        node_id: NodeId,
        slice_count: usize,
    ) -> u8 {
        let count = slice_count.max(1);
        let slice_idx = if let Some(cursor) = self.voice_syllable_cursors.get_mut(&node_id) {
            let idx = *cursor % count;
            *cursor = cursor.wrapping_add(1);
            idx
        } else {
            0
        };
        SAMPLER_SLICE_BASE_NOTE.saturating_add((slice_idx as u8).min(90))
    }

    /// Returns the most recently triggered syllable slice MIDI note for `node_id`
    /// so `NoteOff` releases the exact slice voice that `NoteOn` triggered.
    #[must_use]
    pub(crate) fn last_voice_syllable_note(&self, node_id: NodeId, slice_count: usize) -> u8 {
        let count = slice_count.max(1);
        let next_cursor = self
            .voice_syllable_cursors
            .get(&node_id)
            .copied()
            .unwrap_or(1);
        let prev_idx = next_cursor.wrapping_sub(1) % count;
        SAMPLER_SLICE_BASE_NOTE.saturating_add((prev_idx as u8).min(90))
    }

    /// Returns precomputed downstream `PitchLock` nodes `(node_name, node_id, configured_mode)`
    /// for `source_name` with zero real-time heap allocations (`M40.8`).
    #[inline]
    #[must_use]
    pub(crate) fn cached_downstream_pitch_lock_nodes(
        &self,
        source_name: &str,
    ) -> &[(String, NodeId, u8)] {
        if !self.has_any_pitch_lock_node {
            return &[];
        }
        self.downstream_pitch_lock_cache
            .get(source_name)
            .map_or(&[], Vec::as_slice)
    }

    /// Copies `(node_id, configured_mode)` pairs of downstream `PitchLock` nodes onto a stack
    /// buffer with **0 heap allocations** for real-time MIDI dispatch.
    #[inline]
    #[must_use]
    pub(crate) fn copy_downstream_pitch_locks_stack(
        &self,
        source_name: &str,
        out: &mut [(NodeId, u8); MAX_DOWNSTREAM_PITCH_LOCKS_STACK],
    ) -> usize {
        let cached = self.cached_downstream_pitch_lock_nodes(source_name);
        let count = cached.len().min(MAX_DOWNSTREAM_PITCH_LOCKS_STACK);
        for (slot, &(_, nid, mode)) in out.iter_mut().zip(cached.iter().take(count)) {
            *slot = (nid, mode);
        }
        count
    }

    /// Rebuilds the `O(1)` downstream `PitchLock` lookup cache after graph load or hot-reload.
    pub(crate) fn rebuild_downstream_pitch_lock_cache(&mut self) {
        self.downstream_pitch_lock_cache.clear();
        self.has_any_pitch_lock_node = false;
        let Some(ref graph) = self.current_graph else {
            return;
        };
        let pitch_lock_present = graph
            .nodes
            .values()
            .any(|cfg| resolve_canonical_module(&cfg.module_type) == "PitchLock");
        if !pitch_lock_present {
            return;
        }
        self.has_any_pitch_lock_node = true;
        let mut built = hashbrown::HashMap::new();
        for source_name in graph.nodes.keys() {
            let chain =
                Self::scan_downstream_pitch_lock_nodes(graph, &self.name_to_node_id, source_name);
            if !chain.is_empty() {
                built.insert(source_name.clone(), chain);
            }
        }
        self.downstream_pitch_lock_cache = built;
    }

    /// Walks audio connections downstream from `source_name` (stopping before terminal buses)
    /// and collects all `PitchLock` nodes `(node_name, node_id, configured_mode)` in the chain.
    #[must_use]
    fn scan_downstream_pitch_lock_nodes(
        graph: &crate::types::CompiledGraph,
        name_to_node_id: &hashbrown::HashMap<String, NodeId>,
        source_name: &str,
    ) -> Vec<(String, NodeId, u8)> {
        let mut out = Vec::new();
        let mut visited = HashSet::new();
        let mut stack = vec![source_name.to_string()];

        while let Some(curr) = stack.pop() {
            if !visited.insert(curr.clone()) {
                continue;
            }
            if curr != source_name
                && let Some(cfg) = graph.nodes.get(&curr)
                && resolve_canonical_module(&cfg.module_type) == "PitchLock"
                && let Some(&nid) = name_to_node_id.get(&curr)
            {
                let mode = cfg
                    .params
                    .get("mode")
                    .and_then(serde_json::Value::as_f64)
                    .map_or(PITCH_LOCK_MODE_SCALE, |m| m.round().clamp(0.0, 2.0) as u8);
                out.push((curr.clone(), nid, mode));
            }

            for conn in &graph.connections {
                if conn.source_id == curr
                    && !conn.is_modulation
                    && conn.target_param.is_none()
                    && !crate::types::constants::is_terminal_node(&conn.target_id)
                {
                    stack.push(conn.target_id.clone());
                }
            }
        }
        out
    }

    /// Sets `pitch_offset` on a `Voice(...)` `Sampler` node before triggering a syllable.
    pub(crate) fn set_voice_sampler_pitch_offset(&self, node_id: NodeId, offset_semitones: f32) {
        send_audio_command!(
            self.context.command_sender(),
            AudioCommand::UpdateParam(
                node_id,
                Cow::Borrowed(PORT_SAMPLER_PITCH_OFFSET),
                offset_semitones.clamp(-48.0, 48.0),
            ),
            "process_block:VoicePitchOffset"
        );
    }

    /// Forwards a single-note `NoteOn` + initial `PitchBend` to downstream `PitchLock` nodes
    /// that operate in `#melody` mode (`PITCH_LOCK_MODE_MELODY`).
    pub(crate) fn forward_note_on_to_pitch_locks(
        &mut self,
        downstream: &[(NodeId, u8)],
        midi_num: u8,
        exact_midi: f32,
        vel: f32,
        beat: f64,
        sample_offset: u32,
    ) {
        let fractional_semitones = exact_midi - f32::from(midi_num);
        let bend_norm = (fractional_semitones / MPE_DEFAULT_BEND_RANGE_SEMITONES).clamp(-1.0, 1.0);
        let sender = self.context.command_sender();

        for &(at_node_id, mode) in downstream {
            if mode == PITCH_LOCK_MODE_MELODY {
                let channel =
                    self.mpe_allocator
                        .allocate_channel(node_id_key(at_node_id), midi_num, beat);
                send_audio_command!(
                    sender,
                    AudioCommand::InjectMidiEvent(
                        at_node_id,
                        TimedMidiEvent {
                            timing: sample_offset,
                            event: MidiEvent::NoteOn {
                                channel,
                                note: midi_num,
                                velocity: vel,
                            },
                        },
                    ),
                    "process_block:PitchLockMelodyNoteOn"
                );
                send_audio_command!(
                    sender,
                    AudioCommand::InjectMidiEvent(
                        at_node_id,
                        TimedMidiEvent {
                            timing: sample_offset,
                            event: MidiEvent::PitchBend {
                                channel,
                                value: bend_norm,
                            },
                        },
                    ),
                    "process_block:PitchLockMelodyPitchBend"
                );
            }
        }
    }

    /// Ensures downstream `PitchLock` nodes know the source vocal's `reference_pitch` (Hz)
    /// so `Melody` and `Chord` pitch shifting lock onto the exact target note from sample 0
    /// without 46ms cold-start lag or formant-induced octave errors.
    pub(crate) fn sync_voice_reference_pitch_to_pitch_locks(
        &self,
        downstream: &[(NodeId, u8)],
        voice_base_midi: f32,
    ) {
        let ref_hz = if voice_base_midi <= 0.0 {
            -1.0
        } else {
            audio_engine::theory::midi_to_freq(f64::from(voice_base_midi)) as f32
        };
        for &(at_node_id, _) in downstream {
            send_audio_command!(
                self.context.command_sender(),
                AudioCommand::UpdateParam(at_node_id, Cow::Borrowed("reference_pitch"), ref_hz,),
                "process_block:PitchLockReferencePitch"
            );
        }
    }

    /// Triggers a live interactive MIDI note on `target_name` (or its root generator if `target_name`
    /// is an effect tail such as `vox = Voice(...).pitch_lock(#melody)`).
    ///
    /// Automatically advances the syllable slice cursor for `Voice(...)` tracks and forwards
    /// the live MIDI note to any downstream `PitchLock` processor for zero-latency live vocal play.
    pub fn trigger_live_note(&mut self, target_name: &str, midi_note: u8, velocity: f32) {
        let root_name = self.current_graph.as_ref().map_or_else(
            || target_name.to_string(),
            |g| {
                crate::evaluator::routing_graph::find_root_generator(
                    target_name,
                    &g.nodes,
                    &g.connections,
                )
            },
        );
        let Some(&node_id) = self.name_to_node_id.get(&root_name) else {
            return;
        };
        let vel = velocity.clamp(0.01, 1.0);
        let mut pl_buf = [(NodeId::default(), 0_u8); MAX_DOWNSTREAM_PITCH_LOCKS_STACK];
        let pl_len = self.copy_downstream_pitch_locks_stack(&root_name, &mut pl_buf);
        let downstream = &pl_buf[..pl_len];
        let has_melody_pitch_lock = downstream
            .iter()
            .any(|&(_, mode)| mode == PITCH_LOCK_MODE_MELODY);

        let effective_sampler_note =
            if let Some((slice_count, voice_base_midi)) = self.voice_node_slice_info(&root_name) {
                self.sync_voice_reference_pitch_to_pitch_locks(downstream, voice_base_midi);
                let pitch_offset = if has_melody_pitch_lock {
                    0.0
                } else {
                    f32::from(midi_note) - voice_base_midi
                };
                self.set_voice_sampler_pitch_offset(node_id, pitch_offset);
                self.advance_voice_syllable_note(node_id, slice_count)
            } else {
                midi_note
            };

        if has_melody_pitch_lock {
            self.forward_note_on_to_pitch_locks(
                downstream,
                midi_note,
                f32::from(midi_note),
                vel,
                self.current_beat,
                0,
            );
        }

        let channel = self.mpe_allocator.allocate_channel(
            node_id_key(node_id),
            effective_sampler_note,
            self.current_beat,
        );
        send_audio_command!(
            self.context.command_sender(),
            AudioCommand::InjectMidi(
                node_id,
                vec![TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel,
                        note: effective_sampler_note,
                        velocity: vel,
                    },
                }],
            ),
            "live:NoteOn"
        );
        self.flush_live_commands();
    }

    /// Releases a live interactive MIDI note previously triggered via [`Self::trigger_live_note`].
    pub fn release_live_note(&mut self, target_name: &str, midi_note: u8) {
        let root_name = self.current_graph.as_ref().map_or_else(
            || target_name.to_string(),
            |g| {
                crate::evaluator::routing_graph::find_root_generator(
                    target_name,
                    &g.nodes,
                    &g.connections,
                )
            },
        );
        let Some(&node_id) = self.name_to_node_id.get(&root_name) else {
            return;
        };
        let mut pl_buf = [(NodeId::default(), 0_u8); MAX_DOWNSTREAM_PITCH_LOCKS_STACK];
        let pl_len = self.copy_downstream_pitch_locks_stack(&root_name, &mut pl_buf);
        let downstream = &pl_buf[..pl_len];
        if !downstream.is_empty() {
            self.forward_note_off_to_pitch_locks(downstream, midi_note, 0);
        }
        let effective_sampler_note =
            if let Some((slice_count, _)) = self.voice_node_slice_info(&root_name) {
                self.last_voice_syllable_note(node_id, slice_count)
            } else {
                midi_note
            };
        let channel = self
            .mpe_allocator
            .release_channel(node_id_key(node_id), effective_sampler_note)
            .map_or(MPE_MASTER_CHANNEL, |(ch, _)| ch);
        send_audio_command!(
            self.context.command_sender(),
            AudioCommand::InjectMidi(
                node_id,
                vec![TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel,
                        note: effective_sampler_note,
                        velocity: 0.0,
                    },
                }],
            ),
            "live:NoteOff"
        );
        self.flush_live_commands();
    }

    /// Triggers a live polyphonic chord on `target_name` (stepping the vocal syllable cursor once
    /// and harmonizing all chord notes via downstream `PitchLock(#chord)`).
    pub fn trigger_live_chord(&mut self, target_name: &str, midi_notes: &[u8], velocity: f32) {
        if midi_notes.is_empty() {
            return;
        }
        let root_name = self.current_graph.as_ref().map_or_else(
            || target_name.to_string(),
            |g| {
                crate::evaluator::routing_graph::find_root_generator(
                    target_name,
                    &g.nodes,
                    &g.connections,
                )
            },
        );
        let Some(&node_id) = self.name_to_node_id.get(&root_name) else {
            return;
        };
        let vel = velocity.clamp(0.01, 1.0);
        let mut pl_buf = [(NodeId::default(), 0_u8); MAX_DOWNSTREAM_PITCH_LOCKS_STACK];
        let pl_len = self.copy_downstream_pitch_locks_stack(&root_name, &mut pl_buf);
        let downstream = &pl_buf[..pl_len];
        if !downstream.is_empty() {
            self.forward_chord_on_to_pitch_locks(downstream, midi_notes, vel, self.current_beat, 0);
        }
        if let Some((slice_count, voice_base_midi)) = self.voice_node_slice_info(&root_name)
            && (!downstream.is_empty() || slice_count > 1)
        {
            self.sync_voice_reference_pitch_to_pitch_locks(downstream, voice_base_midi);
            let pitch_offset = if downstream.is_empty() {
                f32::from(midi_notes[0]) - voice_base_midi
            } else {
                0.0
            };
            self.set_voice_sampler_pitch_offset(node_id, pitch_offset);
            let sampler_note = self.advance_voice_syllable_note(node_id, slice_count);
            let channel = self.mpe_allocator.allocate_channel(
                node_id_key(node_id),
                sampler_note,
                self.current_beat,
            );
            send_audio_command!(
                self.context.command_sender(),
                AudioCommand::InjectMidi(
                    node_id,
                    vec![TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOn {
                            channel,
                            note: sampler_note,
                            velocity: vel,
                        },
                    }],
                ),
                "live:VoiceChordOn"
            );
        } else {
            if let Some((_, voice_base_midi)) = self.voice_node_slice_info(&root_name) {
                self.set_voice_sampler_pitch_offset(node_id, 60.0 - voice_base_midi);
            }
            for &n in midi_notes {
                let channel =
                    self.mpe_allocator
                        .allocate_channel(node_id_key(node_id), n, self.current_beat);
                send_audio_command!(
                    self.context.command_sender(),
                    AudioCommand::InjectMidi(
                        node_id,
                        vec![TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOn {
                                channel,
                                note: n,
                                velocity: vel,
                            },
                        }],
                    ),
                    "live:ChordOn"
                );
            }
        }
        self.flush_live_commands();
    }

    /// Releases a live polyphonic chord previously triggered via [`Self::trigger_live_chord`].
    pub fn release_live_chord(&mut self, target_name: &str, midi_notes: &[u8]) {
        let root_name = self.current_graph.as_ref().map_or_else(
            || target_name.to_string(),
            |g| {
                crate::evaluator::routing_graph::find_root_generator(
                    target_name,
                    &g.nodes,
                    &g.connections,
                )
            },
        );
        let Some(&node_id) = self.name_to_node_id.get(&root_name) else {
            return;
        };
        let mut pl_buf = [(NodeId::default(), 0_u8); MAX_DOWNSTREAM_PITCH_LOCKS_STACK];
        let pl_len = self.copy_downstream_pitch_locks_stack(&root_name, &mut pl_buf);
        let downstream = &pl_buf[..pl_len];
        if !downstream.is_empty() {
            self.forward_chord_off_to_pitch_locks(downstream, midi_notes, 0);
        }
        if let Some((slice_count, _)) = self.voice_node_slice_info(&root_name)
            && (!downstream.is_empty() || slice_count > 1)
        {
            let sampler_note = self.last_voice_syllable_note(node_id, slice_count);
            let channel = self
                .mpe_allocator
                .release_channel(node_id_key(node_id), sampler_note)
                .map_or(MPE_MASTER_CHANNEL, |(ch, _)| ch);
            send_audio_command!(
                self.context.command_sender(),
                AudioCommand::InjectMidi(
                    node_id,
                    vec![TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOff {
                            channel,
                            note: sampler_note,
                            velocity: 0.0,
                        },
                    }],
                ),
                "live:VoiceChordOff"
            );
        } else {
            for &n in midi_notes {
                let channel = self
                    .mpe_allocator
                    .release_channel(node_id_key(node_id), n)
                    .map_or(MPE_MASTER_CHANNEL, |(ch, _)| ch);
                send_audio_command!(
                    self.context.command_sender(),
                    AudioCommand::InjectMidi(
                        node_id,
                        vec![TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOff {
                                channel,
                                note: n,
                                velocity: 0.0,
                            },
                        }],
                    ),
                    "live:ChordOff"
                );
            }
        }
        self.flush_live_commands();
    }

    fn flush_live_commands(&mut self) {
        let sender = self.context.command_sender();
        let rx = sender.receiver();
        let prev_rt = self.context.state.realtime_safety_checks;
        self.context.state.realtime_safety_checks = false;
        self.context.state.process_incoming_commands(&rx);
        self.context.state.realtime_safety_checks = prev_rt;
    }

    pub(crate) fn apply_pending_voice_render(&mut self, render: PendingVoiceRender) {
        let PendingVoiceRender {
            node_name,
            node_id,
            sample_name,
            sample_buffer,
            base_midi,
            duration_secs,
            phrase_legato,
            slice_count,
            lyrics,
        } = render;

        self.sample_bank
            .insert(sample_name.to_lowercase(), sample_buffer.clone());
        self.sample_bank
            .insert(node_name.to_lowercase(), sample_buffer.clone());

        let stored_bm_f32 = if base_midi == 0 {
            -1.0_f32
        } else {
            f32::from(base_midi)
        };
        let buf_frames = sample_buffer.data.len() / sample_buffer.channels.max(1);
        let buf_secs = (buf_frames as f64) / f64::from(sample_buffer.sample_rate.max(1.0));
        let sample_key: alloc::sync::Arc<str> = alloc::sync::Arc::from(sample_name.as_str());
        let pcm_arc = alloc::sync::Arc::new(sample_buffer.data.clone());
        self.precomputed_voice_phrases.insert(
            sample_name.clone(),
            super::voice_phrase_rt::PrecomputedVoicePhraseLoad {
                sample_key: alloc::sync::Arc::clone(&sample_key),
                pcm_arc,
                sample_rate: sample_buffer.sample_rate.max(1.0),
                channels: sample_buffer.channels.max(1),
                base_midi: stored_bm_f32,
                duration_secs,
                buf_duration_secs: buf_secs,
                preroll_secs: 0.0,
                phrase_legato,
                slice_count: slice_count.max(1),
            },
        );
        let sample_sr = sample_buffer.sample_rate.max(1.0);
        let initial_sample_key = self
            .voice_node_runtime_state
            .get(&node_id)
            .and_then(|st| st.initial_sample_key.clone())
            .or_else(|| Some(alloc::sync::Arc::clone(&sample_key)));
        self.voice_node_runtime_state.insert(
            node_id,
            super::voice_phrase_rt::VoiceNodeRuntimeState {
                node_name: node_name.clone(),
                phrase_legato,
                voice_syllables: !phrase_legato,
                duration_secs,
                buf_duration_secs: buf_secs,
                sample_rate: sample_sr,
                base_midi: stored_bm_f32,
                slice_count: slice_count.max(1),
                last_loaded_sample_key: Some(sample_key),
                initial_sample_key,
                window_start_beat: -1.0,
                pending_seek_phrase_anchor: None,
            },
        );

        if let Some(ref mut graph) = self.current_graph {
            graph
                .sample_buffers
                .insert(sample_name.clone(), sample_buffer.clone());
            if let Some(node) = graph.nodes.get_mut(&node_name) {
                node.params.insert(
                    crate::types::constants::PARAM_SAMPLE.to_string(),
                    serde_json::Value::from(sample_name),
                );
                node.params
                    .insert("voice_text".to_string(), serde_json::Value::from(lyrics));
                let stored_bm = if base_midi == 0 {
                    -1.0
                } else {
                    f64::from(base_midi)
                };
                node.params.insert(
                    "voice_base_midi".to_string(),
                    serde_json::Value::from(stored_bm),
                );
                node.params.insert(
                    "voice_duration_secs".to_string(),
                    serde_json::Value::from(duration_secs),
                );
                node.params.insert(
                    "voice_phrase_legato".to_string(),
                    serde_json::Value::Bool(phrase_legato),
                );
                node.params.insert(
                    PARAM_SLICE_COUNT.to_string(),
                    serde_json::Value::from(slice_count),
                );
            }
        }

        if let Some((prev_ch, _)) = self
            .mpe_allocator
            .release_channel(node_id_key(node_id), SAMPLER_SLICE_BASE_NOTE)
        {
            send_audio_command!(
                self.context.command_sender(),
                AudioCommand::InjectMidiEvent(
                    node_id,
                    TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOff {
                            channel: prev_ch,
                            note: SAMPLER_SLICE_BASE_NOTE,
                            velocity: 0.0,
                        },
                    },
                ),
                "apply_pending_voice_render:ReleasePrevPhrase"
            );
        }
        send_audio_command!(
            self.context.command_sender(),
            AudioCommand::SendNodeMessage(node_id, audio_engine::graph::GraphMessage::HardStop),
            "apply_pending_voice_render:HardStopSampler"
        );
        let explicit_slices = if sample_buffer.slices.is_empty() {
            None
        } else {
            Some(sample_buffer.slices.as_slice())
        };
        Self::emit_sampler_load(
            node_id,
            sample_buffer.data,
            (sample_buffer.sample_rate, sample_buffer.channels),
            Some(slice_count as u64),
            explicit_slices,
            (0.0, 1.0),
            &self.context.command_sender(),
        );
        self.voice_syllable_cursors.insert(node_id, 0);
        self.voice_phrase_active_until_beat.insert(node_id, -1.0);
        let mut pl_buf = [(NodeId::default(), 0_u8); MAX_DOWNSTREAM_PITCH_LOCKS_STACK];
        let pl_len = self.copy_downstream_pitch_locks_stack(&node_name, &mut pl_buf);
        let ref_midi = if base_midi == 0 {
            -1.0
        } else {
            f32::from(base_midi)
        };
        self.sync_voice_reference_pitch_to_pitch_locks(&pl_buf[..pl_len], ref_midi);
        self.flush_live_commands();
    }

    /// Handles `NoteOn` for a `Voice(...)` node operating in continuous phrase legato mode
    /// (`voice_phrase_legato == true`), returning `true` when handled.
    pub(crate) fn try_dispatch_voice_phrase_legato_note_on(
        &mut self,
        (target_id, node_id): (&str, NodeId),
        downstream_pitch_locks: &[(NodeId, u8)],
        has_melody_pitch_lock: bool,
        (midi_num, exact_midi, vel): (u8, f32, f32),
        (time_in_beats, sample_offset): (f64, u32),
    ) -> bool {
        let Some((phrase_dur_secs, voice_base_midi)) =
            self.voice_node_phrase_legato_info(target_id)
        else {
            return false;
        };
        let is_pre_pitched = voice_base_midi <= 0.0;
        self.sync_voice_reference_pitch_to_pitch_locks(downstream_pitch_locks, voice_base_midi);
        let pitch_offset = if has_melody_pitch_lock || is_pre_pitched {
            0.0
        } else {
            exact_midi - voice_base_midi
        };
        self.set_voice_sampler_pitch_offset(node_id, pitch_offset);
        if has_melody_pitch_lock && !is_pre_pitched {
            self.forward_note_on_to_pitch_locks(
                downstream_pitch_locks,
                midi_num,
                exact_midi,
                vel,
                time_in_beats,
                sample_offset,
            );
        }
        let active_until = self
            .voice_phrase_active_until_beat
            .get(&node_id)
            .copied()
            .unwrap_or(-1.0);
        if time_in_beats < active_until - super::voice_phrase_rt::PHRASE_ACTIVE_END_EPS {
            return true;
        }

        let beats_per_sec = self.effective_beats_per_sec();
        let pending_seek_anchor = self
            .voice_node_runtime_state
            .get_mut(&node_id)
            .and_then(|st| st.pending_seek_phrase_anchor.take());

        if let Some((phrase_start, phrase_end)) = pending_seek_anchor
            && time_in_beats < phrase_end - super::voice_phrase_rt::PHRASE_ACTIVE_END_EPS
        {
            if let Some(st) = self.voice_node_runtime_state.get_mut(&node_id) {
                st.window_start_beat = phrase_start;
            }
            if let Some(slot) = self.voice_phrase_active_until_beat.get_mut(&node_id) {
                *slot = phrase_end;
            }
            let elapsed_secs = ((time_in_beats - phrase_start).max(0.0)) / beats_per_sec;
            let (buf_secs, buf_sr) = self.voice_node_runtime_state.get(&node_id).map_or_else(
                || (phrase_dur_secs, self.sample_rate.max(1.0)),
                |st| (st.buf_duration_secs, st.sample_rate),
            );
            if let Some(start_ratio) = super::voice_phrase_rt::phrase_start_ratio_from_elapsed_secs(
                elapsed_secs,
                buf_secs,
                buf_sr,
            ) {
                let sampler_vel = if is_pre_pitched { 0.85 } else { vel };
                self.emit_voice_phrase_note_on_with_offset(
                    node_id,
                    time_in_beats,
                    sample_offset,
                    sampler_vel,
                    Some(start_ratio),
                );
            }
            return true;
        }

        let phrase_beats = super::voice_phrase_rt::compute_legato_phrase_beats(
            phrase_dur_secs * beats_per_sec,
            is_pre_pitched,
        );
        if let Some(st) = self.voice_node_runtime_state.get_mut(&node_id) {
            st.window_start_beat = time_in_beats;
        }
        if let Some(slot) = self.voice_phrase_active_until_beat.get_mut(&node_id) {
            *slot = time_in_beats + phrase_beats;
        }
        let sampler_vel = if is_pre_pitched { 0.85 } else { vel };
        self.emit_voice_phrase_note_on_with_offset(
            node_id,
            time_in_beats,
            sample_offset,
            sampler_vel,
            None,
        );
        true
    }

    #[must_use]
    fn has_upcoming_in_phrase_legato_note_on(&self, target_id: &str, active_until: f64) -> bool {
        const END_SLOP_BEATS: f64 = 0.05;
        let scan_start = self.next_event_idx.saturating_add(1);
        let Some(tail) = self.sorted_events.get(scan_start..) else {
            return false;
        };
        let cutoff = active_until - super::voice_phrase_rt::PHRASE_ACTIVE_END_EPS;
        for ev in tail {
            if ev.time_in_beats >= cutoff {
                break;
            }
            if ev.target_id != target_id {
                continue;
            }
            if ev.event_type == super::voice_phrase_rt::EVENT_LOAD_VOICE_PHRASE {
                return false;
            }
            if ev.event_type == crate::types::constants::EVENT_NOTE_ON {
                let dur = ev
                    .params
                    .get(crate::types::constants::PARAM_DURATION_BEATS)
                    .or_else(|| ev.params.get("duration"))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                if ev.time_in_beats + dur <= active_until + END_SLOP_BEATS {
                    return true;
                }
            }
        }
        false
    }

    /// Handles `NoteOff` for a `Voice(...)` node operating in continuous phrase legato mode
    /// (`voice_phrase_legato == true`), returning `true` when handled.
    pub(crate) fn try_dispatch_voice_phrase_legato_note_off(
        &mut self,
        target_id: &str,
        node_id: NodeId,
        time_in_beats: f64,
        sample_offset: u32,
    ) -> bool {
        let Some((_, voice_base_midi)) = self.voice_node_phrase_legato_info(target_id) else {
            return false;
        };
        let is_pre_pitched = voice_base_midi <= 0.0;
        let active_until = self
            .voice_phrase_active_until_beat
            .get(&node_id)
            .copied()
            .unwrap_or(-1.0);
        let release_tol = if is_pre_pitched {
            super::voice_phrase_rt::PHRASE_ACTIVE_END_EPS
        } else {
            super::voice_phrase_rt::PITCHED_LEGATO_RELEASE_TOL_BEATS
        };
        if time_in_beats + release_tol < active_until
            || (!is_pre_pitched
                && time_in_beats + super::voice_phrase_rt::PHRASE_ACTIVE_END_EPS < active_until
                && self.has_upcoming_in_phrase_legato_note_on(target_id, active_until))
        {
            return true;
        }
        if let Some(slot) = self.voice_phrase_active_until_beat.get_mut(&node_id) {
            *slot = -1.0;
        }
        if let Some(st) = self.voice_node_runtime_state.get_mut(&node_id) {
            st.window_start_beat = -1.0;
        }
        let channel = self
            .mpe_allocator
            .release_channel(node_id_key(node_id), SAMPLER_SLICE_BASE_NOTE)
            .map_or(MPE_MASTER_CHANNEL, |(ch, _)| ch);
        send_audio_command!(
            self.context.command_sender(),
            AudioCommand::InjectMidiEvent(
                node_id,
                TimedMidiEvent {
                    timing: sample_offset,
                    event: MidiEvent::NoteOff {
                        channel,
                        note: SAMPLER_SLICE_BASE_NOTE,
                        velocity: 0.0,
                    },
                },
            ),
            "process_block:VoicePhraseLegatoNoteOff"
        );
        true
    }

    /// Dispatches a `"load_voice_phrase"` event on the live audio thread using pre-staged `Arc` buffers (`0` RT allocs).
    pub(crate) fn dispatch_load_voice_phrase(&mut self, sample_offset: u32) {
        self.dispatch_load_voice_phrase_at(self.next_event_idx, sample_offset, false);
    }

    /// Off-RT fallback used only if an ad-hoc un-prestaged `"load_voice_phrase"` event was injected dynamically.
    pub(crate) fn dispatch_load_voice_phrase_fallback_off_rt(&mut self, event_idx: usize) {
        let Some(ev) = self.sorted_events.get(event_idx).cloned() else {
            return;
        };
        let Some(&node_id) = self.name_to_node_id.get(&ev.target_id) else {
            return;
        };
        let Some(sample_ref) = ev
            .params
            .get(crate::types::constants::PARAM_SAMPLE)
            .and_then(serde_json::Value::as_str)
        else {
            return;
        };
        let Some(sample_buf) = self.lookup_sample_in_bank(sample_ref).cloned() else {
            return;
        };
        let slice_count = ev
            .params
            .get(PARAM_SLICE_COUNT)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1)
            .max(1) as usize;
        let raw_bm = ev
            .params
            .get("voice_base_midi")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(60.0);
        let base_midi = if raw_bm <= 0.0 {
            0
        } else {
            raw_bm.round().clamp(24.0, 96.0) as u8
        };
        let duration_secs = ev
            .params
            .get("voice_duration_secs")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(2.0);
        let phrase_legato = ev
            .params
            .get("voice_phrase_legato")
            .and_then(serde_json::Value::as_bool)
            .is_some_and(|flag| flag);
        let lyrics = ev
            .params
            .get("voice_text")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string();
        self.apply_pending_voice_render(PendingVoiceRender {
            node_name: ev.target_id,
            node_id,
            sample_name: sample_ref.to_string(),
            sample_buffer: sample_buf,
            base_midi,
            duration_secs,
            phrase_legato,
            slice_count,
            lyrics,
        });
    }

    /// Forwards a `NoteOff` to downstream `#melody` `PitchLock` nodes with **0 heap allocations**.
    pub(crate) fn forward_note_off_to_pitch_locks(
        &mut self,
        downstream: &[(NodeId, u8)],
        midi_num: u8,
        sample_offset: u32,
    ) {
        let sender = self.context.command_sender();
        for &(at_node_id, mode) in downstream {
            if mode == PITCH_LOCK_MODE_MELODY {
                let channel = self
                    .mpe_allocator
                    .release_channel(node_id_key(at_node_id), midi_num)
                    .map_or(MPE_MASTER_CHANNEL, |(ch, _)| ch);
                self.active_glides
                    .retain(|g| !(g.node_id == at_node_id && g.channel == channel));
                let ev = TimedMidiEvent {
                    timing: sample_offset,
                    event: MidiEvent::NoteOff {
                        channel,
                        note: midi_num,
                        velocity: 0.0,
                    },
                };
                send_audio_command!(
                    sender,
                    AudioCommand::InjectMidiEvent(at_node_id, ev),
                    "process_block:PitchLockMelodyNoteOff"
                );
            }
        }
    }

    /// Forwards a polyphonic chord (`notes`) to all downstream `PitchLock` nodes with **0 heap allocations**.
    pub(crate) fn forward_chord_on_to_pitch_locks(
        &mut self,
        downstream: &[(NodeId, u8)],
        notes: &[u8],
        vel: f32,
        beat: f64,
        sample_offset: u32,
    ) {
        let tuning_bend =
            (self.tuning_semitone_offset() / MPE_DEFAULT_BEND_RANGE_SEMITONES).clamp(-1.0, 1.0);
        let sender = self.context.command_sender();
        for &(at_node_id, mode) in downstream {
            if mode != PITCH_LOCK_MODE_CHORD {
                send_audio_command!(
                    sender,
                    AudioCommand::UpdateParam(
                        at_node_id,
                        Cow::Borrowed("mode"),
                        f32::from(PITCH_LOCK_MODE_CHORD),
                    ),
                    "process_block:PitchLockSwitchToChordMode"
                );
            }
            for &midi_num in notes {
                let channel =
                    self.mpe_allocator
                        .allocate_channel(node_id_key(at_node_id), midi_num, beat);
                send_audio_command!(
                    sender,
                    AudioCommand::InjectMidiEvent(
                        at_node_id,
                        TimedMidiEvent {
                            timing: sample_offset,
                            event: MidiEvent::NoteOn {
                                channel,
                                note: midi_num,
                                velocity: vel,
                            },
                        },
                    ),
                    "process_block:PitchLockChordOn"
                );
                send_audio_command!(
                    sender,
                    AudioCommand::InjectMidiEvent(
                        at_node_id,
                        TimedMidiEvent {
                            timing: sample_offset,
                            event: MidiEvent::PitchBend {
                                channel,
                                value: tuning_bend,
                            },
                        },
                    ),
                    "process_block:PitchLockChordBend"
                );
            }
        }
    }

    /// Releases held chord notes on all downstream `PitchLock` nodes with **0 heap allocations**.
    pub(crate) fn forward_chord_off_to_pitch_locks(
        &mut self,
        downstream: &[(NodeId, u8)],
        notes: &[u8],
        sample_offset: u32,
    ) {
        let sender = self.context.command_sender();
        for &(at_node_id, _) in downstream {
            for &midi_num in notes {
                let channel = self
                    .mpe_allocator
                    .release_channel(node_id_key(at_node_id), midi_num)
                    .map_or(MPE_MASTER_CHANNEL, |(ch, _)| ch);
                let event = MidiEvent::NoteOff {
                    channel,
                    note: midi_num,
                    velocity: 0.0,
                };
                let ev = TimedMidiEvent {
                    timing: sample_offset,
                    event,
                };
                let cmd = AudioCommand::InjectMidiEvent(at_node_id, ev);
                send_audio_command!(sender, cmd, "PitchLockChordOff");
            }
        }
    }
}
