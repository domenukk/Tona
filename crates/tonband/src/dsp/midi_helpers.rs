//! Shared MIDI note-on parsing helpers for physical-modeling modules.
//!
//! Both the resonator and waveguide modules need to process MIDI note-on
//! events from two sources: pending (buffered) events and live input events.
//! This module extracts that duplicated logic.

use crate::{
    events::{MidiEvent, TimedMidiEvent},
    graph::AudioBufferPool,
};

/// Result of processing MIDI note-on events.
#[derive(Debug, Clone, Copy)]
pub struct NoteOnResult {
    /// The frequency of the last note-on event, if any.
    pub freq: Option<f32>,
    /// The normalized velocity (`0.0..=1.0`) of the last note-on event, if any.
    pub velocity: Option<f32>,
    /// The number of excitation samples to trigger, if any.
    pub excitation_samples: Option<usize>,
    /// Sub-block frame timing delay onset in samples, if any.
    pub onset_delay: Option<usize>,
    /// True if an All Sound Off (`CC 120`) occurred with no subsequent `NoteOn`.
    pub all_sound_off: bool,
    /// True if an All Notes Off (`CC 123`) occurred with no subsequent `NoteOn`.
    pub all_notes_off: bool,
}

#[inline]
fn apply_note_on_or_panic(ev: &TimedMidiEvent, excitation_len: usize, result: &mut NoteOnResult) {
    match ev.event {
        MidiEvent::NoteOn { note, velocity, .. } if velocity > 0.0 => {
            let norm_vel =
                crate::dsp::velocity_matrix::VelocityMatrix::normalize_midi_velocity(velocity);
            result.freq = Some(crate::fast_math::midi_note_to_freq(note));
            result.velocity = Some(norm_vel);
            result.excitation_samples = Some(excitation_len);
            result.onset_delay = Some(ev.timing as usize);
            result.all_sound_off = false;
            result.all_notes_off = false;
        }
        MidiEvent::ControlChange {
            controller: crate::dsp::sub_block_slicer::MIDI_CC_ALL_SOUND_OFF,
            ..
        } => {
            result.freq = None;
            result.velocity = None;
            result.excitation_samples = None;
            result.onset_delay = None;
            result.all_sound_off = true;
            result.all_notes_off = false;
        }
        MidiEvent::ControlChange {
            controller: crate::dsp::sub_block_slicer::MIDI_CC_ALL_NOTES_OFF,
            ..
        } => {
            result.freq = None;
            result.velocity = None;
            result.excitation_samples = None;
            result.onset_delay = None;
            result.all_notes_off = true;
        }
        _ => {}
    }
}

/// Drains pending MIDI events and processes input MIDI events.
///
/// Looks for note-on events with non-zero velocity and tracks trailing MIDI
/// panic controls (`CC 120` All Sound Off / `CC 123` All Notes Off). Returns
/// the frequency and excitation duration from the *last* note-on event found
/// (if any, after any earlier panic CC).
///
/// `pending_midi` is drained completely. `input_midi` (if `Some`) is consumed
/// and the buffer returned to `pool`.
pub fn process_note_on_events<const N: usize>(
    pending_midi: &mut heapless::Vec<TimedMidiEvent, N>,
    input_midi: Option<crate::buffer_pool::PooledBuffer<TimedMidiEvent>>,
    sample_rate: f32,
    pool: &mut AudioBufferPool,
) -> NoteOnResult {
    let mut result = NoteOnResult {
        freq: None,
        velocity: None,
        excitation_samples: None,
        onset_delay: None,
        all_sound_off: false,
        all_notes_off: false,
    };

    let excitation_len = (sample_rate * 0.001) as usize;

    // Drain pending MIDI events
    for ev in pending_midi.iter() {
        apply_note_on_or_panic(ev, excitation_len, &mut result);
    }
    pending_midi.clear();

    // Process input MIDI events
    if let Some(events) = input_midi {
        for ev in events.as_vec() {
            apply_note_on_or_panic(ev, excitation_len, &mut result);
        }
        pool.return_midi_buffer(events);
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{buffer_pool::PooledBuffer, events::MidiEvent, graph::AudioBufferPool};

    const TEST_SAMPLE_RATE: f32 = 48_000.0;
    /// (48000 * 0.001) as usize — the excitation length at `TEST_SAMPLE_RATE`.
    const EXPECTED_EXCITATION: usize = 48;

    fn note_on(note: u8, velocity: f32) -> TimedMidiEvent {
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity,
            },
        }
    }

    #[test]
    fn test_pending_note_on_sets_freq_and_excitation() {
        let mut pending: heapless::Vec<TimedMidiEvent, 256> = heapless::Vec::new();
        pending.push(note_on(69, 1.0)).expect("pending capacity");
        let mut pool = AudioBufferPool::new();

        let result = process_note_on_events(&mut pending, None, TEST_SAMPLE_RATE, &mut pool);

        assert_eq!(result.freq, Some(crate::fast_math::midi_note_to_freq(69)));
        assert_eq!(result.excitation_samples, Some(EXPECTED_EXCITATION));
        assert!(pending.is_empty(), "pending events must be drained");
    }

    #[test]
    fn test_zero_velocity_note_on_ignored_but_drained() {
        let mut pending: heapless::Vec<TimedMidiEvent, 256> = heapless::Vec::new();
        pending.push(note_on(69, 0.0)).expect("pending capacity");
        let mut pool = AudioBufferPool::new();

        let result = process_note_on_events(&mut pending, None, TEST_SAMPLE_RATE, &mut pool);

        assert_eq!(result.freq, None);
        assert_eq!(result.excitation_samples, None);
        assert!(
            pending.is_empty(),
            "pending events must be drained even when ignored"
        );
    }

    #[test]
    fn test_non_note_on_event_ignored() {
        let mut pending: heapless::Vec<TimedMidiEvent, 256> = heapless::Vec::new();
        pending
            .push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note: 69,
                    velocity: 1.0,
                },
            })
            .expect("pending capacity");
        let mut pool = AudioBufferPool::new();

        let result = process_note_on_events(&mut pending, None, TEST_SAMPLE_RATE, &mut pool);

        assert_eq!(result.freq, None);
        assert_eq!(result.excitation_samples, None);
    }

    #[test]
    fn test_empty_inputs_produce_no_result() {
        let mut pending: heapless::Vec<TimedMidiEvent, 256> = heapless::Vec::new();
        let mut pool = AudioBufferPool::new();

        let result = process_note_on_events(&mut pending, None, TEST_SAMPLE_RATE, &mut pool);

        assert_eq!(result.freq, None);
        assert_eq!(result.excitation_samples, None);
    }

    #[test]
    fn test_last_note_on_wins() {
        let mut pending: heapless::Vec<TimedMidiEvent, 256> = heapless::Vec::new();
        pending.push(note_on(60, 1.0)).expect("pending capacity");
        pending.push(note_on(72, 1.0)).expect("pending capacity");
        let mut pool = AudioBufferPool::new();

        let result = process_note_on_events(&mut pending, None, TEST_SAMPLE_RATE, &mut pool);

        // The frequency from the *last* note-on event should be reported.
        assert_eq!(result.freq, Some(crate::fast_math::midi_note_to_freq(72)));
        assert_ne!(
            crate::fast_math::midi_note_to_freq(60),
            crate::fast_math::midi_note_to_freq(72),
            "sanity: notes 60 and 72 must map to different frequencies"
        );
    }

    #[test]
    fn test_input_midi_note_on_processed_and_buffer_returned() {
        let mut pending: heapless::Vec<TimedMidiEvent, 256> = heapless::Vec::new();
        let mut pool = AudioBufferPool::new();
        let input = PooledBuffer::new(alloc::vec![note_on(64, 0.8)]);

        let result = process_note_on_events(&mut pending, Some(input), TEST_SAMPLE_RATE, &mut pool);

        assert_eq!(result.freq, Some(crate::fast_math::midi_note_to_freq(64)));
        assert_eq!(result.excitation_samples, Some(EXPECTED_EXCITATION));

        // The consumed input buffer is returned to the pool; a freshly obtained
        // buffer is cleared and therefore empty.
        let reused = pool.get_midi_buffer();
        assert!(
            reused.as_vec().is_empty(),
            "buffers handed out by the pool must be cleared"
        );
        pool.return_midi_buffer(reused);
    }
}
