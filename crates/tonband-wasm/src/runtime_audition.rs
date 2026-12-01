//! Zero-allocation live note/drum/slice audition, synth envelope controls, and PCM sample-bank
//! registration bindings for [`crate::WasmAudioRuntime`].

use audio_engine::{data_model::MidiEvent, events::TimedMidiEvent, graph::NodeId};
use wasm_bindgen::prelude::*;

use crate::{
    WasmAudioRuntime, browser_preview,
    constants::{
        DRUM_AUDITION_TAIL_SECS, MAX_NOTE_DURATION_SECS, MAX_SAMPLE_RATE_HZ, MIN_AUDITION_VELOCITY,
        MIN_NOTE_DURATION_FRAMES, MIN_NOTE_DURATION_SECS, MIN_SAMPLE_RATE_HZ, STEREO_CHANNEL_COUNT,
    },
    mix_and_metronome::downmix_multichannel_to_stereo,
    node_lookup::parse_note_name_to_midi,
    runtime_render::PendingNoteOff,
};

const MAX_RELEASE_NODES: usize = 8;
const PAUSED_RELEASE_TAIL_SECS: f32 = 0.5;

#[wasm_bindgen]
impl WasmAudioRuntime {
    /// Triggers a dedicated non-mutating Browser Instrument Preview voice (`0` RT allocations).
    pub fn preview_instrument(
        &mut self,
        slug: &str,
        note_name: &str,
        velocity: f32,
        duration_sec: f32,
    ) -> bool {
        if !duration_sec.is_finite() || !velocity.is_finite() || slug.trim().is_empty() {
            return false;
        }
        self.flush_armed_stop_declick_before_audition();
        self.browser_preview
            .trigger_archetype(slug, note_name, duration_sec, velocity)
            > 0
    }

    /// Triggers an audition note (`note_name`, e.g. `"C4"` or `"Eb3"`) for `duration_sec` seconds
    /// at `velocity` (`0.05..=1.0`) on the matching synth track or un-spawned browser preview
    /// voice (`0` RT allocations). Returns `false` if `duration_sec` or `velocity` is non-finite.
    pub fn play_note(
        &mut self,
        note_name: &str,
        duration_sec: f32,
        waveform: &str,
        velocity: f32,
    ) -> bool {
        if !duration_sec.is_finite() || !velocity.is_finite() {
            return false;
        }
        self.flush_armed_stop_declick_before_audition();
        let trimmed = waveform.trim();
        let explicit_slug = browser_preview::is_explicit_browser_instrument_slug(trimmed);
        if !explicit_slug {
            self.ensure_default_graph();
        }
        let target_opt = if explicit_slug {
            self.find_exact_generator_node_id(trimmed)
        } else {
            self.find_synth_node_id(trimmed)
        };
        let clamped_vel = velocity.clamp(MIN_AUDITION_VELOCITY, 1.0);
        let clamped_dur = duration_sec.clamp(MIN_NOTE_DURATION_SECS, MAX_NOTE_DURATION_SECS);
        let Some(target_node_id) = target_opt else {
            return self.browser_preview.trigger_archetype(
                trimmed,
                note_name,
                clamped_dur,
                clamped_vel,
            ) > 0;
        };
        let midi_note = parse_note_name_to_midi(note_name);
        self.runtime.context.state.inject_midi_event_in_place(
            target_node_id,
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: midi_note,
                    velocity: clamped_vel,
                },
            },
        );
        let dur_frames =
            ((clamped_dur * self.sample_rate).round() as usize).max(MIN_NOTE_DURATION_FRAMES);
        self.enqueue_pending_note_off(PendingNoteOff {
            target_node_id,
            note: midi_note,
            remaining_frames: dur_frames,
        });
        self.audition_frames_remaining = self
            .audition_frames_remaining
            .max(dur_frames + (self.sample_rate as usize));
        true
    }

    /// Releases a held audition note (`note_name`, e.g. `"C4"`), optionally scoped to a specific
    /// `instrument_id` or `waveform` so unrelated synth tracks keep sustaining (`0` RT allocations
    /// via [`Self::note_off_scoped`]).
    pub fn note_off(&mut self, note_name: &str, target_hint: Option<String>) -> bool {
        self.note_off_internal(note_name, target_hint.as_deref())
    }

    /// Releases a held audition note (`note_name`) scoped to `target_hint` (`""` for unscoped)
    /// with strictly zero heap allocations.
    pub fn note_off_scoped(&mut self, note_name: &str, target_hint: &str) -> bool {
        let opt = (!target_hint.trim().is_empty()).then_some(target_hint);
        self.note_off_internal(note_name, opt)
    }

    pub(crate) fn note_off_internal(&mut self, note_name: &str, target_hint: Option<&str>) -> bool {
        let midi_note = parse_note_name_to_midi(note_name);
        let preview_released = self.browser_preview.release_note(midi_note);
        if let Some(raw_hint) = target_hint.map(str::trim).filter(|s| !s.is_empty()) {
            let scoped_opt = if browser_preview::is_explicit_browser_instrument_slug(raw_hint) {
                self.find_exact_generator_node_id(raw_hint)
            } else {
                self.find_synth_node_id(raw_hint)
            };
            let Some(scoped_node_id) = scoped_opt else {
                if preview_released && self.audition_frames_remaining > 0 {
                    let tail_frames =
                        (self.sample_rate * PAUSED_RELEASE_TAIL_SECS).round() as usize;
                    self.audition_frames_remaining =
                        self.audition_frames_remaining.max(tail_frames);
                }
                return preview_released;
            };
            let mut idx = 0usize;
            while idx < self.pending_note_offs.len() {
                let entry = self.pending_note_offs[idx];
                if entry.note == midi_note && entry.target_node_id == scoped_node_id {
                    self.pending_note_offs.swap_remove(idx);
                } else {
                    idx += 1;
                }
            }
            self.runtime.context.state.inject_midi_event_in_place(
                scoped_node_id,
                TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel: 0,
                        note: midi_note,
                        velocity: 0.0,
                    },
                },
            );
            if self.audition_frames_remaining > 0 {
                let tail_frames = (self.sample_rate * PAUSED_RELEASE_TAIL_SECS).round() as usize;
                self.audition_frames_remaining = self.audition_frames_remaining.max(tail_frames);
            }
            return true;
        }

        let mut released_nodes: [Option<NodeId>; MAX_RELEASE_NODES] = [None; MAX_RELEASE_NODES];
        let mut released_count = 0usize;

        let mut idx = 0usize;
        while idx < self.pending_note_offs.len() {
            if self.pending_note_offs[idx].note == midi_note {
                let removed = self.pending_note_offs.swap_remove(idx);
                let already_sent =
                    released_nodes[..released_count].contains(&Some(removed.target_node_id));
                if !already_sent {
                    self.runtime.context.state.inject_midi_event_in_place(
                        removed.target_node_id,
                        TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOff {
                                channel: 0,
                                note: midi_note,
                                velocity: 0.0,
                            },
                        },
                    );
                    if released_count < MAX_RELEASE_NODES {
                        released_nodes[released_count] = Some(removed.target_node_id);
                        released_count += 1;
                    }
                }
            } else {
                idx += 1;
            }
        }

        if released_count == 0 {
            let fallback_targets = [
                self.lookup.default_lead_synth_id,
                self.lookup.default_sub_synth_id,
                self.lookup.default_any_melodic_id,
            ];
            for maybe_id in fallback_targets {
                let Some(node_id) = maybe_id else {
                    continue;
                };
                if released_nodes[..released_count].contains(&Some(node_id)) {
                    continue;
                }
                self.runtime.context.state.inject_midi_event_in_place(
                    node_id,
                    TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOff {
                            channel: 0,
                            note: midi_note,
                            velocity: 0.0,
                        },
                    },
                );
                if released_count < MAX_RELEASE_NODES {
                    released_nodes[released_count] = Some(node_id);
                    released_count += 1;
                }
            }
        }

        if (released_count > 0 || preview_released) && self.audition_frames_remaining > 0 {
            let tail_frames = (self.sample_rate * PAUSED_RELEASE_TAIL_SECS).round() as usize;
            self.audition_frames_remaining = self.audition_frames_remaining.max(tail_frames);
        }
        released_count > 0 || preview_released
    }

    /// Triggers a one-shot drum hit (`"kick"`, `"snare"`, `"clap"`, `"hat"`, `"open_hat"`,
    /// `"tom"`, `"ride"`, browser drum slug, or track name) at `velocity` (`0.05..=1.0`) with
    /// zero heap allocations. Returns `false` if `velocity` is non-finite.
    pub fn play_drum(&mut self, drum_type: &str, velocity: f32) -> bool {
        if !velocity.is_finite() {
            return false;
        }
        self.flush_armed_stop_declick_before_audition();
        let trimmed = drum_type.trim();
        let explicit_drum_slug = browser_preview::is_explicit_browser_drum_slug(trimmed);
        if !explicit_drum_slug {
            self.ensure_default_graph();
        }
        let clamped_vel = velocity.clamp(MIN_AUDITION_VELOCITY, 1.0);
        let exact_track_drum = self.find_exact_generator_node_id(trimmed).filter(|&nid| {
            self.lookup
                .nodes
                .iter()
                .any(|n| n.node_id == nid && (n.is_drum || n.is_sampler))
        });
        let target_opt = if explicit_drum_slug {
            exact_track_drum.and_then(|nid| {
                self.find_drum_target_id(trimmed)
                    .map(|(_, midi)| (nid, midi))
            })
        } else {
            self.find_drum_target_id(trimmed)
        };
        let Some((target_node_id, midi_note)) = target_opt else {
            return self.browser_preview.trigger_drum(trimmed, clamped_vel) > 0;
        };
        self.runtime.context.state.inject_midi_event_in_place(
            target_node_id,
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: midi_note,
                    velocity: clamped_vel,
                },
            },
        );
        self.audition_frames_remaining = self
            .audition_frames_remaining
            .max((self.sample_rate * DRUM_AUDITION_TAIL_SECS) as usize);
        true
    }

    /// Triggers a sliced region on a `Sampler` track or registered sample (`params`:
    /// `[sliceIdx, sliceCount, startRatio, endRatio, durationSec, pitchSt, cutoffHz, q, velocity, repeats]`)
    /// with zero heap allocations.
    pub fn play_sample_slice(
        &mut self,
        sample_name: &str,
        params: &[f32],
        is_reversed: bool,
        _filter_type: &str,
    ) -> bool {
        self.play_sample_slice_internal(sample_name, params, is_reversed)
    }

    /// Plays a non-mutating Sample Browser preview of `sample_name` (`start = 0.0`, `end = 1.0`,
    /// up to `4.0 s`) through a dedicated preview voice without modifying any live `Sampler`
    /// track's `cutoff`, `resonance`, `pitch`, `start`, or `end` parameters (`0` RT allocations).
    pub fn preview_sample(&mut self, sample_name: &str, max_duration_sec: f32) -> bool {
        if !max_duration_sec.is_finite() || max_duration_sec <= 0.0 {
            return false;
        }
        self.flush_armed_stop_declick_before_audition();
        self.enqueue_preview_sample_voice(sample_name, max_duration_sec)
    }

    /// Updates ADSR envelope times (in ms), sustain (`0..=1`), saturation drive (`0..=1`), and
    /// reverb mix (`0..=1`) on the active lead synth with zero heap allocations.
    pub fn set_synth_params(
        &mut self,
        attack_ms: f32,
        decay_ms: f32,
        sustain: f32,
        release_ms: f32,
        drive: f32,
        reverb_mix: f32,
    ) {
        self.set_synth_params_internal(attack_ms, decay_ms, sustain, release_ms, drive, reverb_mix);
    }

    /// Registers interleaved `f32` PCM audio under `name` in the runtime sample bank for `Sample`
    /// and `Audio` tracks. Inputs with `channels > 2` are downmixed cleanly to stereo.
    /// Returns `false` if `sample_rate` is non-finite/non-positive, `channels == 0`, or `pcm`
    /// contains fewer than one frame.
    pub fn register_sample_pcm(
        &mut self,
        name: &str,
        pcm: &[f32],
        sample_rate: f32,
        channels: usize,
    ) -> bool {
        if !sample_rate.is_finite() || sample_rate <= 0.0 || channels == 0 || pcm.len() < channels {
            return false;
        }
        let clamped_sr = sample_rate.clamp(MIN_SAMPLE_RATE_HZ, MAX_SAMPLE_RATE_HZ);
        let (stored_pcm, stored_channels) = if channels > STEREO_CHANNEL_COUNT {
            (
                downmix_multichannel_to_stereo(pcm, channels),
                STEREO_CHANNEL_COUNT,
            )
        } else {
            let aligned_len = (pcm.len() / channels) * channels;
            (pcm[..aligned_len].to_vec(), channels)
        };
        self.runtime
            .register_sample(name, stored_pcm, clamped_sr, stored_channels);
        self.sync_registered_samples_from_bank();
        self.rebuild_spanning_clip_table();
        true
    }
}
