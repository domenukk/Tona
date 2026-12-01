use tonband::events::{MidiClockSync, MidiMessage, MidiParser};

#[test]
fn test_parse_note_on_off() {
    let mut parser = MidiParser::new();

    // Note On channel 1, Note 60, Velocity 100
    assert_eq!(parser.parse_byte(0x90), None);
    assert_eq!(parser.parse_byte(60), None);
    if let Some(MidiMessage::NoteOn {
        channel,
        note,
        velocity,
    }) = parser.parse_byte(100)
    {
        assert_eq!(channel, 0);
        assert_eq!(note, 60);
        assert_eq!(velocity, 100);
    } else {
        panic!("Failed to parse note on");
    }

    // Note Off via Velocity 0
    assert_eq!(parser.parse_byte(0x90), None);
    assert_eq!(parser.parse_byte(61), None);
    if let Some(MidiMessage::NoteOn {
        channel,
        note,
        velocity,
    }) = parser.parse_byte(0)
    {
        // Technically pure MIDI specifies velocity 0 is NoteOff, but our parser
        // keeps it as NoteOn velocity 0. The engine converts it later.
        assert_eq!(channel, 0);
        assert_eq!(note, 61);
        assert_eq!(velocity, 0);
    } else {
        panic!("Failed to parse note on (vel 0)");
    }

    // Proper Note Off channel 2, Note 62
    assert_eq!(parser.parse_byte(0x81), None);
    assert_eq!(parser.parse_byte(62), None);
    if let Some(MidiMessage::NoteOff { channel, note, .. }) = parser.parse_byte(64) {
        assert_eq!(channel, 1);
        assert_eq!(note, 62);
    } else {
        panic!("Failed to parse note off");
    }
}

#[test]
fn test_parse_running_status() {
    let mut parser = MidiParser::new();

    // Note On initially
    assert_eq!(parser.parse_byte(0x90), None);
    assert_eq!(parser.parse_byte(60), None);
    assert!(parser.parse_byte(100).is_some());

    // Without 0x90 again, send another note
    assert_eq!(parser.parse_byte(62), None);
    if let Some(MidiMessage::NoteOn {
        channel,
        note,
        velocity,
    }) = parser.parse_byte(80)
    {
        assert_eq!(channel, 0);
        assert_eq!(note, 62);
        assert_eq!(velocity, 80);
    } else {
        panic!("Failed to parse running status note on");
    }
}

#[test]
fn test_parse_interleaved_realtime() {
    let mut parser = MidiParser::new();

    assert_eq!(parser.parse_byte(0x90), None);
    assert_eq!(parser.parse_byte(60), None);

    // OH NO! A MIDI CLOCK APPEARS MID-MESSAGE!
    if parser.parse_byte(0xF8) == Some(MidiMessage::Clock) {
        // Success, but our state should NOT be corrupt
    } else {
        panic!("Failed to catch realtime clock");
    }

    // Now send the velocity of the interrupted Note On
    if let Some(MidiMessage::NoteOn {
        channel,
        note,
        velocity,
    }) = parser.parse_byte(100)
    {
        assert_eq!(channel, 0);
        assert_eq!(note, 60);
        assert_eq!(velocity, 100);
    } else {
        panic!("State corrupted by realtime message");
    }
}

#[test]
fn test_parse_pitch_bend() {
    let mut parser = MidiParser::new();

    // Pitch Bend channel 1
    assert_eq!(parser.parse_byte(0xE0), None);
    assert_eq!(parser.parse_byte(0x00), None); // LSB
    if let Some(MidiMessage::PitchBend { channel, value }) = parser.parse_byte(0x40) {
        // MSB
        assert_eq!(channel, 0);
        assert_eq!(value, 0x2000); // 14-bit center value
    } else {
        panic!("Failed to parse pitch bend");
    }
}

#[test]
fn test_parse_sysex_buffer() {
    let mut parser = MidiParser::new();

    // Sysex Start
    assert_eq!(parser.parse_byte(0xF0), None);
    // Manufacturer ID
    assert_eq!(parser.parse_byte(0x7E), None);
    assert_eq!(parser.parse_byte(0x01), None);
    assert_eq!(parser.parse_byte(0x02), None);
    assert_eq!(parser.parse_byte(0x03), None);

    // We can even intercept realtime ticks inside SysEx
    if parser.parse_byte(0xF8) == Some(MidiMessage::Clock) {
    } else {
        panic!("Realtime should fire inside sysex");
    }

    assert_eq!(parser.parse_byte(0x05), None);

    // EOX (End of Exclusive)
    if let Some(MidiMessage::SysEx(buffer)) = parser.parse_byte(0xF7) {
        assert_eq!(buffer.len(), 5);
        assert_eq!(buffer.as_slice(), &[0x7E, 0x01, 0x02, 0x03, 0x05]);
    } else {
        panic!("Failed to flush SysEx buffer");
    }
}

#[test]
fn test_midi_clock_sync_ema() {
    let mut sync = MidiClockSync::new();

    // 120 BPM = 2 beats per second = 500ms per beat
    // 24 ticks per beat = 500ms / 24 = 20.8333ms per tick
    let interval_us: u64 = 20_833;

    let mut now: u64 = 1_000_000;

    for i in 1..=10 {
        let bpm = sync.process_tick(now);
        now += interval_us;

        if i <= 2 {
            // First 2 ticks don't return BPM to let the EMA settle
            assert!(bpm.is_none());
        } else {
            let b = bpm.unwrap();
            if i >= 6 {
                // After 6 ticks we should get a BPM extremely close to 120
                assert!(
                    (b - 120.0).abs() < 1.0,
                    "BPM did not lock onto 120 (got {b} at iteration {i})"
                );
            }
        }
    }

    // Add horrific jitter to one tick
    now += 5_000; // 5ms jitter on top of the already incremented now
    let bpm = sync.process_tick(now).unwrap();
    // EMA should prevent wild fluctuations, keeping it near 120 despite massive jitter
    assert!(
        (bpm - 120.0).abs() < 10.0,
        "EMA failed to smooth jitter, bpm jumped to {bpm}"
    );
}

#[test]
fn test_parse_mtc() {
    let mut parser = MidiParser::new();

    // MTC Quarter Frame is 0xF1 followed by 1 data byte
    assert_eq!(parser.parse_byte(0xF1), None);
    if let Some(MidiMessage::MidiTimeCode(data)) = parser.parse_byte(0x24) {
        assert_eq!(data, 0x24);
    } else {
        panic!("Failed to parse MTC Quarter Frame");
    }
}
