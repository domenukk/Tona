use std::path::Path;

use bevy::prelude::*;
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};

use crate::core::data_model::{NoteEvent, SequencerData, SequencerState};

const TICKS_PER_STEP: u32 = 120; // 480 PPQ / 4
/// Middle C (C4) MIDI note number used as the base pitch for synth track indices.
const MIDI_MIDDLE_C: usize = 60;
/// Maximum 7-bit MIDI note / velocity value.
const MIDI_MAX_DATA_BYTE: usize = 127;

/// Exports the current sequencer state to a MIDI file.
///
/// # Errors
///
/// Returns an error if the file cannot be written.
pub fn export_midi(sequencer_state: &SequencerState, path: &Path) -> std::io::Result<()> {
    let bytes = export_midi_to_bytes(sequencer_state);
    std::fs::write(path, bytes)
}

#[must_use]
/// Converts the sequencer state to standard MIDI file bytes.
pub fn export_midi_to_bytes(sequencer_state: &SequencerState) -> Vec<u8> {
    let mut smf = Smf::new(Header::new(Format::Parallel, Timing::Metrical(480.into())));

    // Track 0: Meta
    let mut meta_track = Vec::new();
    let tempo_micro = (60_000_000.0 / 120.0) as u32; // Note: Hardcoded to 120 BPM. Future: Fetch from ProjectData.
    meta_track.push(TrackEvent {
        delta: 0.into(),
        kind: TrackEventKind::Meta(MetaMessage::Tempo(tempo_micro.into())),
    });
    meta_track.push(TrackEvent {
        delta: 0.into(),
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });
    smf.tracks.push(meta_track);

    let current_pattern = sequencer_state.current_pattern_index;

    // Drums (Channel 10)
    let drum_track = create_drum_track(sequencer_state, current_pattern);
    smf.tracks.push(drum_track);

    // Synth Tracks
    let synth_tracks = [(7, 0), (8, 1), (9, 2), (10, 3)];
    for (track_idx, channel) in synth_tracks {
        let synth_track = create_synth_track(sequencer_state, current_pattern, track_idx, channel);
        smf.tracks.push(synth_track);
    }

    let mut buffer = Vec::new();
    if let Err(e) = smf.write(&mut midly::io::IoWrap(&mut buffer)) {
        error!("Failed to serialize MIDI to in-memory buffer: {e:?}");
    }
    buffer
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AbsEvent {
    time: u32,
    kind: TrackEventKind<'static>,
}

fn create_drum_track(
    sequencer_state: &SequencerState,
    current_pattern: usize,
) -> Vec<TrackEvent<'static>> {
    let mut drum_track = Vec::new();
    let mut drum_events = Vec::new();
    let drum_map = [36, 38, 42, 56, 45, 39, 49];

    for (track_idx, &midi_note) in drum_map.iter().enumerate() {
        let Some(pattern) = sequencer_state
            .sequencer_data
            .tracks
            .get(track_idx)
            .and_then(|track| track.patterns.get(current_pattern))
        else {
            continue;
        };
        for note in &pattern.notes {
            let time_f = (note.step * TICKS_PER_STEP as f32).round();
            let time = if time_f >= 0.0 { time_f as u32 } else { 0 };
            let duration_f = (note.duration * TICKS_PER_STEP as f32).round();
            let duration = if duration_f >= 0.0 {
                duration_f as u32
            } else {
                0
            };
            let velocity = (note.velocity.clamp(0.0, 1.0) * MIDI_MAX_DATA_BYTE as f32) as u8;

            drum_events.push(AbsEvent {
                time,
                kind: TrackEventKind::Midi {
                    channel: 9.into(),
                    message: MidiMessage::NoteOn {
                        key: midi_note.into(),
                        vel: velocity.into(),
                    },
                },
            });
            drum_events.push(AbsEvent {
                time: time + duration,
                kind: TrackEventKind::Midi {
                    channel: 9.into(),
                    message: MidiMessage::NoteOff {
                        key: midi_note.into(),
                        vel: 0.into(),
                    },
                },
            });
        }
    }

    drum_events.sort_by_key(|a| a.time);
    let mut last_time = 0;
    for event in drum_events {
        let delta = event.time - last_time;
        last_time = event.time;
        drum_track.push(TrackEvent {
            delta: delta.into(),
            kind: event.kind,
        });
    }
    drum_track.push(TrackEvent {
        delta: 0.into(),
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });
    drum_track
}

fn create_synth_track(
    sequencer_state: &SequencerState,
    current_pattern: usize,
    track_idx: usize,
    channel: u8,
) -> Vec<TrackEvent<'static>> {
    let mut track_events = Vec::new();
    let mut abs_events = Vec::new();
    if let Some(pattern) = sequencer_state
        .sequencer_data
        .tracks
        .get(track_idx)
        .and_then(|track| track.patterns.get(current_pattern))
    {
        for note in &pattern.notes {
            let time_f = (note.step * TICKS_PER_STEP as f32).round();
            let time = if time_f >= 0.0 { time_f as u32 } else { 0 };
            let duration_f = (note.duration * TICKS_PER_STEP as f32).round();
            let duration = if duration_f >= 0.0 {
                duration_f as u32
            } else {
                0
            };
            let velocity = (note.velocity.clamp(0.0, 1.0) * MIDI_MAX_DATA_BYTE as f32) as u8;
            let midi_note = MIDI_MIDDLE_C
                .saturating_add(note.note_index)
                .min(MIDI_MAX_DATA_BYTE) as u8;

            abs_events.push(AbsEvent {
                time,
                kind: TrackEventKind::Midi {
                    channel: channel.into(),
                    message: MidiMessage::NoteOn {
                        key: midi_note.into(),
                        vel: velocity.into(),
                    },
                },
            });
            abs_events.push(AbsEvent {
                time: time + duration,
                kind: TrackEventKind::Midi {
                    channel: channel.into(),
                    message: MidiMessage::NoteOff {
                        key: midi_note.into(),
                        vel: 0.into(),
                    },
                },
            });
        }
    }

    abs_events.sort_by_key(|a| a.time);
    let mut last_time = 0;
    for event in abs_events {
        let delta = event.time - last_time;
        last_time = event.time;
        track_events.push(TrackEvent {
            delta: delta.into(),
            kind: event.kind,
        });
    }
    track_events.push(TrackEvent {
        delta: 0.into(),
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });
    track_events
}

// Track state to handle NoteOff and calculate duration
struct PendingNote {
    note_index: usize,
    step: f32,
    velocity: f32,
    abs_time: u32,
}

/// Imports a MIDI file into drum data.
///
/// # Errors
///
/// Returns an error if the file cannot be read or parsed.
pub fn import_midi(path: &Path) -> std::io::Result<SequencerData> {
    let bytes = std::fs::read(path)?;
    import_midi_from_bytes(&bytes)
}

/// Imports MIDI data from bytes.
///
/// # Errors
///
/// Returns an error if the data is not valid MIDI.
pub fn import_midi_from_bytes(bytes: &[u8]) -> std::io::Result<SequencerData> {
    let smf =
        Smf::parse(bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    let mut drum_data = SequencerData::default();
    drum_data.clear(0); // Clear pattern 0
    let current_pattern = 0;

    let mut pending_notes: std::collections::HashMap<(u8, u8), PendingNote> =
        std::collections::HashMap::new();

    for track in smf.tracks {
        let mut abs_time = 0;
        for event in track {
            abs_time += event.delta.as_int();

            if let TrackEventKind::Midi { channel, message } = event.kind {
                let ch = channel.as_int();
                match message {
                    MidiMessage::NoteOn { key, vel } => {
                        let velocity = f32::from(vel.as_int()) / 127.0;
                        if velocity > 0.0 {
                            let note = key.as_int();
                            let step = abs_time as f32 / TICKS_PER_STEP as f32;
                            pending_notes.insert(
                                (ch, note),
                                PendingNote {
                                    note_index: note as usize,
                                    step,
                                    velocity,
                                    abs_time,
                                },
                            );
                        } else {
                            // Velocity 0 = NoteOff
                            handle_note_off(
                                &mut drum_data,
                                &mut pending_notes,
                                ch,
                                key.as_int(),
                                abs_time,
                                current_pattern,
                            );
                        }
                    }
                    MidiMessage::NoteOff { key, .. } => {
                        handle_note_off(
                            &mut drum_data,
                            &mut pending_notes,
                            ch,
                            key.as_int(),
                            abs_time,
                            current_pattern,
                        );
                    }
                    _ => {}
                }
            }
        }
    }

    Ok(drum_data)
}

fn handle_note_off(
    drum_data: &mut SequencerData,
    pending: &mut std::collections::HashMap<(u8, u8), PendingNote>,
    ch: u8,
    note: u8,
    abs_time: u32,
    current_pattern: usize,
) {
    if let Some(pending_note) = pending.remove(&(ch, note)) {
        let duration =
            abs_time.saturating_sub(pending_note.abs_time) as f32 / TICKS_PER_STEP as f32;

        if ch == 9 {
            let track_idx = match note {
                36 | 35 => Some(0),
                38 | 40 => Some(1),
                42 | 44 | 46 => Some(2),
                56 => Some(3),
                41 | 43 | 45 | 47 | 48 | 50 => Some(4),
                39 => Some(5),
                49 | 57 => Some(6),
                _ => None,
            };
            if let Some(idx) = track_idx
                && let Some(pattern) = drum_data
                    .tracks
                    .get_mut(idx)
                    .and_then(|track| track.patterns.get_mut(current_pattern))
            {
                pattern.add_note(NoteEvent {
                    step: pending_note.step,
                    note,
                    note_index: 0,
                    duration,
                    velocity: pending_note.velocity,
                    ..Default::default()
                });
            }
        } else {
            let track_idx = match ch {
                0 => Some(7),
                1 => Some(8),
                2 => Some(9),
                3 => Some(10),
                _ => None,
            };
            if let Some(idx) = track_idx
                && let Some(pattern) = drum_data
                    .tracks
                    .get_mut(idx)
                    .and_then(|track| track.patterns.get_mut(current_pattern))
            {
                pattern.add_note(NoteEvent {
                    step: pending_note.step,
                    note,
                    note_index: pending_note.note_index.saturating_sub(MIDI_MIDDLE_C),
                    duration,
                    velocity: pending_note.velocity,
                    ..Default::default()
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_export_midi_handles_out_of_bounds_pattern_and_truncated_tracks() {
        let mut oob_pattern_state = SequencerState::default();
        oob_pattern_state.current_pattern_index = 999;
        let bytes = export_midi_to_bytes(&oob_pattern_state);
        let parsed =
            Smf::parse(&bytes).expect("out-of-bounds pattern export must remain valid SMF");
        assert_ne!(parsed.tracks.len(), 0);

        let mut truncated_state = SequencerState::default();
        truncated_state.sequencer_data.tracks.clear();
        let bytes_empty = export_midi_to_bytes(&truncated_state);
        let parsed_empty =
            Smf::parse(&bytes_empty).expect("truncated tracks export must remain valid SMF");
        assert_ne!(parsed_empty.tracks.len(), 0);
    }

    #[test]
    fn test_export_midi_clamps_high_synth_note_index_without_panic() {
        let mut state = SequencerState::default();
        if let Some(pattern) = state
            .sequencer_data
            .tracks
            .get_mut(7)
            .and_then(|track| track.patterns.get_mut(0))
        {
            pattern.add_note(NoteEvent {
                step: 0.0,
                note: 60,
                note_index: usize::MAX,
                duration: 1.0,
                velocity: 1.5,
                ..Default::default()
            });
        }
        let bytes = export_midi_to_bytes(&state);
        let smf = Smf::parse(&bytes).expect("clamped synth note export must parse cleanly");
        let found_clamped = smf.tracks.iter().flatten().any(|ev| {
            matches!(
                ev.kind,
                TrackEventKind::Midi {
                    message: MidiMessage::NoteOn { key, vel },
                    ..
                } if key.as_int() == 127 && vel.as_int() == 127
            )
        });
        assert!(
            found_clamped,
            "Oversized synth note_index and velocity must clamp cleanly to 127"
        );
    }
}
