//! Round-trip tests for MIDI event serialization and parsing.

use tonband::events::{
    midi::{MidiEvent, MidiMessage},
    parser::MidiParser,
};

#[test]
fn test_note_on_round_trip() {
    for channel in 0..16u8 {
        for note in [0u8, 60, 127] {
            for &velocity in &[0.0f32, 0.5, 1.0] {
                let original = MidiEvent::NoteOn {
                    channel,
                    note,
                    velocity,
                };
                let raw = original.to_raw();
                let parsed = MidiEvent::from_raw(&raw);

                if velocity == 0.0 {
                    // NoteOn with velocity 0 -> NoteOff
                    let expected = MidiEvent::NoteOff {
                        channel,
                        note,
                        velocity: 0.0,
                    };
                    assert_eq!(
                        parsed,
                        Some(expected),
                        "NoteOn vel=0 ch={channel} note={note} should parse as NoteOff"
                    );
                } else {
                    assert!(parsed.is_some(), "NoteOn should parse");
                    if let Some(MidiEvent::NoteOn {
                        channel: ch,
                        note: n,
                        velocity: v,
                    }) = parsed
                    {
                        assert_eq!(ch, channel);
                        assert_eq!(n, note);
                        // Velocity is quantized to 7-bit: allow ±1/127 error
                        assert!(
                            (v - velocity).abs() < 0.01,
                            "Velocity round-trip: {velocity} -> {v}"
                        );
                    } else {
                        panic!("Expected NoteOn, got {parsed:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn test_note_off_round_trip() {
    for channel in [0u8, 5, 15] {
        for note in [0u8, 60, 127] {
            let original = MidiEvent::NoteOff {
                channel,
                note,
                velocity: 0.5,
            };
            let raw = original.to_raw();
            let parsed = MidiEvent::from_raw(&raw).expect("NoteOff should parse");
            if let MidiEvent::NoteOff {
                channel: ch,
                note: n,
                velocity: v,
            } = parsed
            {
                assert_eq!(ch, channel);
                assert_eq!(n, note);
                assert!((v - 0.5).abs() < 0.01);
            } else {
                panic!("Expected NoteOff, got {parsed:?}");
            }
        }
    }
}

#[test]
fn test_control_change_round_trip() {
    for channel in [0u8, 7, 15] {
        for controller in [0u8, 1, 64, 127] {
            for &value in &[0.0f32, 0.5, 1.0] {
                let original = MidiEvent::ControlChange {
                    channel,
                    controller,
                    value,
                };
                let raw = original.to_raw();
                let parsed = MidiEvent::from_raw(&raw).expect("CC should parse");
                if let MidiEvent::ControlChange {
                    channel: ch,
                    controller: cc,
                    value: v,
                } = parsed
                {
                    assert_eq!(ch, channel);
                    assert_eq!(cc, controller);
                    assert!((v - value).abs() < 0.01);
                } else {
                    panic!("Expected CC, got {parsed:?}");
                }
            }
        }
    }
}

#[test]
fn test_pitch_bend_round_trip() {
    for channel in [0u8, 7, 15] {
        for &value in &[-1.0f32, 0.0, 0.5, 1.0] {
            let original = MidiEvent::PitchBend { channel, value };
            let raw = original.to_raw();
            let parsed = MidiEvent::from_raw(&raw).expect("PitchBend should parse");
            if let MidiEvent::PitchBend {
                channel: ch,
                value: v,
            } = parsed
            {
                assert_eq!(ch, channel);
                // 14-bit quantization: allow small error
                assert!(
                    (v - value).abs() < 0.001,
                    "PitchBend round-trip: {value} -> {v}"
                );
            } else {
                panic!("Expected PitchBend, got {parsed:?}");
            }
        }
    }
}

#[test]
fn test_program_change_round_trip() {
    for channel in [0u8, 7, 15] {
        for program in [0u8, 64, 127] {
            let original = MidiEvent::ProgramChange { channel, program };
            let raw = original.to_raw();
            let parsed = MidiEvent::from_raw(&raw).expect("ProgramChange should parse");
            if let MidiEvent::ProgramChange {
                channel: ch,
                program: p,
            } = parsed
            {
                assert_eq!(ch, channel);
                assert_eq!(p, program);
            } else {
                panic!("Expected ProgramChange, got {parsed:?}");
            }
        }
    }
}

#[test]
fn test_poly_pressure_round_trip() {
    for channel in [0u8, 7, 15] {
        for note in [0u8, 60, 127] {
            let original = MidiEvent::PolyPressure {
                channel,
                note,
                pressure: 0.5,
            };
            let raw = original.to_raw();
            let parsed = MidiEvent::from_raw(&raw).expect("PolyPressure should parse");
            if let MidiEvent::PolyPressure {
                channel: ch,
                note: n,
                pressure: p,
            } = parsed
            {
                assert_eq!(ch, channel);
                assert_eq!(n, note);
                assert!((p - 0.5).abs() < 0.01);
            } else {
                panic!("Expected PolyPressure, got {parsed:?}");
            }
        }
    }
}

#[test]
fn test_channel_pressure_round_trip() {
    for channel in [0u8, 7, 15] {
        let original = MidiEvent::ChannelPressure {
            channel,
            pressure: 0.75,
        };
        let raw = original.to_raw();
        let parsed = MidiEvent::from_raw(&raw).expect("ChannelPressure should parse");
        if let MidiEvent::ChannelPressure {
            channel: ch,
            pressure: p,
        } = parsed
        {
            assert_eq!(ch, channel);
            assert!((p - 0.75).abs() < 0.01);
        } else {
            panic!("Expected ChannelPressure, got {parsed:?}");
        }
    }
}

#[test]
fn test_system_messages_round_trip() {
    let cases = [
        (MidiEvent::Clock, [0xF8, 0, 0]),
        (MidiEvent::Start, [0xFA, 0, 0]),
        (MidiEvent::Continue, [0xFB, 0, 0]),
        (MidiEvent::Stop, [0xFC, 0, 0]),
    ];

    for (original, expected_raw) in &cases {
        let raw = original.to_raw();
        assert_eq!(&raw, expected_raw, "Raw bytes mismatch for {original:?}");

        let parsed = MidiEvent::from_raw(&raw).expect("System message should parse");
        assert_eq!(
            &parsed, original,
            "System message round-trip failed for {original:?}"
        );
    }
}

#[test]
fn test_song_position_round_trip() {
    for &value in &[0u16, 100, 8191, 16_383] {
        let original = MidiEvent::SongPositionPointer { value };
        let raw = original.to_raw();
        let parsed = MidiEvent::from_raw(&raw).expect("SongPosition should parse");
        if let MidiEvent::SongPositionPointer { value: v } = parsed {
            assert_eq!(v, value, "SongPosition round-trip: {value} -> {v}");
        } else {
            panic!("Expected SongPositionPointer, got {parsed:?}");
        }
    }
}

#[test]
fn test_song_select_round_trip() {
    for song in [0u8, 64, 127] {
        let original = MidiEvent::SongSelect { song };
        let raw = original.to_raw();
        let parsed = MidiEvent::from_raw(&raw).expect("SongSelect should parse");
        if let MidiEvent::SongSelect { song: s } = parsed {
            assert_eq!(s, song);
        } else {
            panic!("Expected SongSelect, got {parsed:?}");
        }
    }
}

#[test]
fn test_midi_time_code_round_trip() {
    for msg in [0u8, 64, 127] {
        let original = MidiEvent::MidiTimeCode { msg };
        let raw = original.to_raw();
        let parsed = MidiEvent::from_raw(&raw).expect("MidiTimeCode should parse");
        if let MidiEvent::MidiTimeCode { msg: m } = parsed {
            assert_eq!(m, msg);
        } else {
            panic!("Expected MidiTimeCode, got {parsed:?}");
        }
    }
}

#[test]
fn test_from_raw_invalid_status() {
    // Status byte < 0x80 should return None
    let raw = [0x00, 0x00, 0x00];
    assert!(MidiEvent::from_raw(&raw).is_none());

    let raw = [0x7F, 0x60, 0x40];
    assert!(MidiEvent::from_raw(&raw).is_none());
}

#[test]
fn test_parser_note_on() {
    let mut parser = MidiParser::new();
    // Note On: 0x90, note 60, velocity 100
    assert!(parser.parse_byte(0x90).is_none());
    assert!(parser.parse_byte(60).is_none());
    let msg = parser.parse_byte(100).expect("Should produce NoteOn");
    assert_eq!(
        msg,
        MidiMessage::NoteOn {
            channel: 0,
            note: 60,
            velocity: 100
        }
    );
}

#[test]
fn test_parser_note_off() {
    let mut parser = MidiParser::new();
    // Note Off: 0x80, note 60, velocity 64
    assert!(parser.parse_byte(0x80).is_none());
    assert!(parser.parse_byte(60).is_none());
    let msg = parser.parse_byte(64).expect("Should produce NoteOff");
    assert_eq!(
        msg,
        MidiMessage::NoteOff {
            channel: 0,
            note: 60,
            velocity: 64
        }
    );
}

#[test]
fn test_parser_note_on_zero_velocity() {
    let mut parser = MidiParser::new();
    // Note On with velocity 0 is still NoteOn in the parser (not converted to NoteOff)
    assert!(parser.parse_byte(0x90).is_none());
    assert!(parser.parse_byte(60).is_none());
    let msg = parser.parse_byte(0).expect("Should produce NoteOn vel=0");
    assert_eq!(
        msg,
        MidiMessage::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0
        }
    );
}

#[test]
fn test_parser_control_change() {
    let mut parser = MidiParser::new();
    // CC: 0xB0, controller 1 (mod wheel), value 127
    assert!(parser.parse_byte(0xB0).is_none());
    assert!(parser.parse_byte(1).is_none());
    let msg = parser.parse_byte(127).expect("Should produce CC");
    assert_eq!(
        msg,
        MidiMessage::ControlChange {
            channel: 0,
            controller: 1,
            value: 127
        }
    );
}

#[test]
fn test_parser_pitch_bend() {
    let mut parser = MidiParser::new();
    // Pitch Bend: 0xE0, LSB, MSB
    assert!(parser.parse_byte(0xE0).is_none());
    assert!(parser.parse_byte(0).is_none());
    let msg = parser.parse_byte(64).expect("Should produce PitchBend");
    assert_eq!(
        msg,
        MidiMessage::PitchBend {
            channel: 0,
            value: 64 << 7
        }
    );
}

#[test]
fn test_parser_clock() {
    let mut parser = MidiParser::new();
    let msg = parser.parse_byte(0xF8).expect("Should produce Clock");
    assert_eq!(msg, MidiMessage::Clock);
}

#[test]
fn test_parser_start_continue_stop() {
    let mut parser = MidiParser::new();

    let msg = parser.parse_byte(0xFA).expect("Should produce Start");
    assert_eq!(msg, MidiMessage::Start);

    let msg = parser.parse_byte(0xFB).expect("Should produce Continue");
    assert_eq!(msg, MidiMessage::Continue);

    let msg = parser.parse_byte(0xFC).expect("Should produce Stop");
    assert_eq!(msg, MidiMessage::Stop);
}

#[test]
fn test_parser_system_reset() {
    let mut parser = MidiParser::new();
    let msg = parser.parse_byte(0xFF).expect("Should produce SystemReset");
    assert_eq!(msg, MidiMessage::SystemReset);
}

#[test]
fn test_parser_running_status() {
    let mut parser = MidiParser::new();

    // First message: Note On ch 0
    assert!(parser.parse_byte(0x90).is_none());
    assert!(parser.parse_byte(60).is_none());
    let msg1 = parser.parse_byte(100).expect("First NoteOn");
    assert_eq!(
        msg1,
        MidiMessage::NoteOn {
            channel: 0,
            note: 60,
            velocity: 100
        }
    );

    // Running status: second note without status byte
    assert!(parser.parse_byte(62).is_none()); // note
    let msg2 = parser.parse_byte(80).expect("Running status NoteOn");
    assert_eq!(
        msg2,
        MidiMessage::NoteOn {
            channel: 0,
            note: 62,
            velocity: 80
        }
    );
}

#[test]
fn test_parser_channel_pressure() {
    let mut parser = MidiParser::new();
    // Channel Pressure: 0xD0, pressure byte
    assert!(parser.parse_byte(0xD0).is_none());
    let msg = parser
        .parse_byte(100)
        .expect("Should produce ChannelPressure");
    assert_eq!(
        msg,
        MidiMessage::ChannelPressure {
            channel: 0,
            pressure: 100
        }
    );
}

#[test]
fn test_parser_poly_pressure() {
    let mut parser = MidiParser::new();
    // Poly Pressure: 0xA0, note, pressure
    assert!(parser.parse_byte(0xA0).is_none());
    assert!(parser.parse_byte(60).is_none());
    let msg = parser.parse_byte(80).expect("Should produce PolyPressure");
    assert_eq!(
        msg,
        MidiMessage::PolyPressure {
            channel: 0,
            note: 60,
            pressure: 80
        }
    );
}

#[test]
fn test_parser_sysex() {
    let mut parser = MidiParser::new();
    // SysEx: F0 data... F7
    assert!(parser.parse_byte(0xF0).is_none()); // SysEx start
    assert!(parser.parse_byte(0x7E).is_none()); // data
    assert!(parser.parse_byte(0x01).is_none()); // data
    let msg = parser.parse_byte(0xF7).expect("Should produce SysEx");
    if let MidiMessage::SysEx(data) = msg {
        assert_eq!(data.len(), 2);
        assert_eq!(data[0], 0x7E);
        assert_eq!(data[1], 0x01);
    } else {
        panic!("Expected SysEx, got {msg:?}");
    }
}

#[test]
fn test_parser_tune_request() {
    let mut parser = MidiParser::new();
    let msg = parser.parse_byte(0xF6).expect("Should produce TuneRequest");
    assert_eq!(msg, MidiMessage::TuneRequest);
}

#[test]
fn test_parser_song_position() {
    let mut parser = MidiParser::new();
    assert!(parser.parse_byte(0xF2).is_none());
    assert!(parser.parse_byte(0x20).is_none()); // LSB
    let msg = parser
        .parse_byte(0x04)
        .expect("Should produce SongPosition");
    assert_eq!(msg, MidiMessage::SongPositionPointer((0x04 << 7) | 0x20));
}

#[test]
fn test_parser_song_select() {
    let mut parser = MidiParser::new();
    assert!(parser.parse_byte(0xF3).is_none());
    let msg = parser.parse_byte(5).expect("Should produce SongSelect");
    assert_eq!(msg, MidiMessage::SongSelect(5));
}

#[test]
fn test_parser_midi_time_code() {
    let mut parser = MidiParser::new();
    assert!(parser.parse_byte(0xF1).is_none());
    let msg = parser
        .parse_byte(0x30)
        .expect("Should produce MidiTimeCode");
    assert_eq!(msg, MidiMessage::MidiTimeCode(0x30));
}

#[test]
fn test_parser_realtime_interrupts_message() {
    let mut parser = MidiParser::new();

    // Start a NoteOn
    assert!(parser.parse_byte(0x90).is_none());
    assert!(parser.parse_byte(60).is_none());

    // Real-time message should be produced immediately without disrupting parsing
    let clock = parser.parse_byte(0xF8).expect("Clock should arrive");
    assert_eq!(clock, MidiMessage::Clock);

    // Continue the NoteOn
    let msg = parser.parse_byte(100).expect("NoteOn should complete");
    assert_eq!(
        msg,
        MidiMessage::NoteOn {
            channel: 0,
            note: 60,
            velocity: 100
        }
    );
}

#[test]
fn test_parser_all_channels() {
    let mut parser = MidiParser::new();

    for ch in 0..16u8 {
        let status = 0x90 | ch;
        assert!(parser.parse_byte(status).is_none());
        assert!(parser.parse_byte(60).is_none());
        let msg = parser.parse_byte(100).expect("NoteOn on all channels");
        assert_eq!(
            msg,
            MidiMessage::NoteOn {
                channel: ch,
                note: 60,
                velocity: 100
            }
        );
    }
}
