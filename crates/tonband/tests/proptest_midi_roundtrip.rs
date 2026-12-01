//! Property-based tests for MIDI event serialization/deserialization roundtrips.
//!
//! Validates that `MidiEvent::to_raw()` → `MidiEvent::from_raw()` produces
//! equivalent events, and that the raw encoding preserves channel/note/velocity
//! information within MIDI's 7-bit precision limits.

#![cfg(not(target_arch = "wasm32"))]

use proptest::prelude::*;
use tonband::events::{MidiEvent, TimedMidiEvent};

/// Strategy for generating valid MIDI channels (0-15).
fn midi_channel() -> impl Strategy<Value = u8> {
    0u8..=15
}

/// Strategy for generating valid MIDI note numbers (0-127).
fn midi_note() -> impl Strategy<Value = u8> {
    0u8..=127
}

/// Strategy for generating normalized velocity/pressure (0.0-1.0).
fn normalized_value() -> impl Strategy<Value = f32> {
    0.0f32..=1.0
}

/// Strategy for generating non-zero velocity (avoids NoteOn→NoteOff conversion).
fn nonzero_velocity() -> impl Strategy<Value = f32> {
    (1.0f32 / 127.0)..=1.0
}

proptest! {
    /// `NoteOn` roundtrip: `to_raw` → `from_raw` must reconstruct the same event
    /// within 7-bit quantization tolerance (1/127 ≈ 0.0079).
    #[test]
    fn note_on_roundtrip(
        channel in midi_channel(),
        note in midi_note(),
        velocity in nonzero_velocity(),
    ) {
        let event = MidiEvent::NoteOn { channel, note, velocity };
        let raw = event.to_raw();
        let decoded = MidiEvent::from_raw(&raw);

        prop_assert!(decoded.is_some(), "NoteOn from_raw returned None");
        let decoded = decoded.unwrap();

        match decoded {
            MidiEvent::NoteOn {
                channel: ch,
                note: n,
                velocity: v,
            } => {
                prop_assert_eq!(ch, channel & 0x0F);
                prop_assert_eq!(n, note & 0x7F);
                // Velocity is quantized to 7-bit: allow 1/127 tolerance
                prop_assert!(
                    (v - velocity).abs() < 0.01,
                    "Velocity roundtrip error: sent {velocity}, got {v}"
                );
            }
            other => prop_assert!(false, "Expected NoteOn, got {:?}", other),
        }
    }

    /// `NoteOff` roundtrip preserves channel and note.
    #[test]
    fn note_off_roundtrip(
        channel in midi_channel(),
        note in midi_note(),
        velocity in normalized_value(),
    ) {
        let event = MidiEvent::NoteOff { channel, note, velocity };
        let raw = event.to_raw();
        let decoded = MidiEvent::from_raw(&raw);

        prop_assert!(decoded.is_some(), "NoteOff from_raw returned None");
        let decoded = decoded.unwrap();

        match decoded {
            MidiEvent::NoteOff {
                channel: ch,
                note: n,
                velocity: v,
            } => {
                prop_assert_eq!(ch, channel & 0x0F);
                prop_assert_eq!(n, note & 0x7F);
                prop_assert!(
                    (v - velocity).abs() < 0.01,
                    "NoteOff velocity error: sent {velocity}, got {v}"
                );
            }
            other => prop_assert!(false, "Expected NoteOff, got {:?}", other),
        }
    }

    /// `ControlChange` roundtrip preserves channel, controller, and value.
    #[test]
    fn cc_roundtrip(
        channel in midi_channel(),
        controller in 0u8..=127,
        value in normalized_value(),
    ) {
        let event = MidiEvent::ControlChange { channel, controller, value };
        let raw = event.to_raw();
        let decoded = MidiEvent::from_raw(&raw);

        prop_assert!(decoded.is_some(), "CC from_raw returned None");
        match decoded.unwrap() {
            MidiEvent::ControlChange {
                channel: ch,
                controller: cc,
                value: v,
            } => {
                prop_assert_eq!(ch, channel & 0x0F);
                prop_assert_eq!(cc, controller & 0x7F);
                prop_assert!(
                    (v - value).abs() < 0.01,
                    "CC value error: sent {value}, got {v}"
                );
            }
            other => prop_assert!(false, "Expected CC, got {:?}", other),
        }
    }

    /// `PitchBend` roundtrip preserves channel and value within 14-bit precision.
    #[test]
    fn pitch_bend_roundtrip(
        channel in midi_channel(),
        value in -1.0f32..1.0,
    ) {
        let event = MidiEvent::PitchBend { channel, value };
        let raw = event.to_raw();
        let decoded = MidiEvent::from_raw(&raw);

        prop_assert!(decoded.is_some(), "PitchBend from_raw returned None");
        match decoded.unwrap() {
            MidiEvent::PitchBend {
                channel: ch,
                value: v,
            } => {
                prop_assert_eq!(ch, channel & 0x0F);
                // 14-bit resolution: tolerance ≈ 2/8192 ≈ 0.000_24
                prop_assert!(
                    (v - value).abs() < 0.002,
                    "PitchBend value error: sent {value}, got {v}"
                );
            }
            other => prop_assert!(false, "Expected PitchBend, got {:?}", other),
        }
    }

    /// `PolyPressure` roundtrip preserves channel, note, and pressure.
    #[test]
    fn poly_pressure_roundtrip(
        channel in midi_channel(),
        note in midi_note(),
        pressure in normalized_value(),
    ) {
        let event = MidiEvent::PolyPressure { channel, note, pressure };
        let raw = event.to_raw();
        let decoded = MidiEvent::from_raw(&raw);

        prop_assert!(decoded.is_some(), "PolyPressure from_raw returned None");
        match decoded.unwrap() {
            MidiEvent::PolyPressure {
                channel: ch,
                note: n,
                pressure: p,
            } => {
                prop_assert_eq!(ch, channel & 0x0F);
                prop_assert_eq!(n, note & 0x7F);
                prop_assert!(
                    (p - pressure).abs() < 0.01,
                    "Pressure error: sent {pressure}, got {p}"
                );
            }
            other => prop_assert!(false, "Expected PolyPressure, got {:?}", other),
        }
    }

    /// `ChannelPressure` roundtrip.
    #[test]
    fn channel_pressure_roundtrip(
        channel in midi_channel(),
        pressure in normalized_value(),
    ) {
        let event = MidiEvent::ChannelPressure { channel, pressure };
        let raw = event.to_raw();
        let decoded = MidiEvent::from_raw(&raw);

        prop_assert!(decoded.is_some(), "ChannelPressure from_raw returned None");
        match decoded.unwrap() {
            MidiEvent::ChannelPressure {
                channel: ch,
                pressure: p,
            } => {
                prop_assert_eq!(ch, channel & 0x0F);
                prop_assert!(
                    (p - pressure).abs() < 0.01,
                    "ChannelPressure error: sent {pressure}, got {p}"
                );
            }
            other => prop_assert!(false, "Expected ChannelPressure, got {:?}", other),
        }
    }

    /// `ProgramChange` roundtrip.
    #[test]
    fn program_change_roundtrip(
        channel in midi_channel(),
        program in 0u8..=127,
    ) {
        let event = MidiEvent::ProgramChange { channel, program };
        let raw = event.to_raw();
        let decoded = MidiEvent::from_raw(&raw);

        prop_assert!(decoded.is_some(), "ProgramChange from_raw returned None");
        match decoded.unwrap() {
            MidiEvent::ProgramChange {
                channel: ch,
                program: p,
            } => {
                prop_assert_eq!(ch, channel & 0x0F);
                prop_assert_eq!(p, program & 0x7F);
            }
            other => prop_assert!(false, "Expected ProgramChange, got {:?}", other),
        }
    }

    /// `TimedMidiEvent` serde roundtrip: serialize to JSON and back.
    #[test]
    fn timed_midi_event_serde_roundtrip(
        timing in 0u32..1024,
        channel in midi_channel(),
        note in midi_note(),
        velocity in normalized_value(),
    ) {
        let event = TimedMidiEvent {
            timing,
            event: MidiEvent::NoteOn { channel, note, velocity },
        };

        let json = serde_json::to_string(&event).unwrap();
        let decoded: TimedMidiEvent = serde_json::from_str(&json).unwrap();

        prop_assert_eq!(decoded.timing, timing);
        prop_assert_eq!(decoded.event, event.event);
    }
}
