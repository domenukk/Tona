use super::midi::MidiMessage;

#[derive(Debug, Clone, Copy, Default)]
pub enum ParserState {
    #[default]
    Idle,
    NoteOn1 {
        channel: u8,
    },
    NoteOn2 {
        channel: u8,
        note: u8,
    },
    NoteOff1 {
        channel: u8,
    },
    NoteOff2 {
        channel: u8,
        note: u8,
    },
    ControlChange1 {
        channel: u8,
    },
    ControlChange2 {
        channel: u8,
        controller: u8,
    },
    PitchBend1 {
        channel: u8,
    },
    PitchBend2 {
        channel: u8,
        lsb: u8,
    },
    PolyPressure1 {
        channel: u8,
    },
    PolyPressure2 {
        channel: u8,
        note: u8,
    },
    ChannelPressure1 {
        channel: u8,
    },
    SysEx,
    MidiTimeCode,
    SongPosition1,
    SongPosition2 {
        lsb: u8,
    },
    SongSelect,
    ProgramChange1 {
        channel: u8,
    },
}

#[derive(Debug)]
pub struct MidiParser {
    state: ParserState,
    running_status: u8,
    sysex_buffer: heapless::Vec<u8, 256>,
}

impl Default for MidiParser {
    fn default() -> Self {
        Self::new()
    }
}

impl MidiParser {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: ParserState::Idle,
            running_status: 0,
            sysex_buffer: heapless::Vec::new(),
        }
    }

    pub fn parse_byte(&mut self, byte: u8) -> Option<MidiMessage> {
        if byte >= 0xF8 {
            return Self::parse_realtime_byte(byte);
        }
        if byte >= 0x80 {
            return self.handle_status_byte(byte);
        }
        self.apply_running_status();
        self.dispatch_data_byte(byte)
    }

    /// Handles real-time MIDI bytes (0xF8–0xFF) that can occur at any time.
    const fn parse_realtime_byte(byte: u8) -> Option<MidiMessage> {
        match byte {
            0xF8 => Some(MidiMessage::Clock),
            0xFA => Some(MidiMessage::Start),
            0xFB => Some(MidiMessage::Continue),
            0xFC => Some(MidiMessage::Stop),
            0xFF => Some(MidiMessage::SystemReset),
            _ => None,
        }
    }

    /// Handles status bytes (0x80–0xF7), updating parser state for channel/system messages.
    fn handle_status_byte(&mut self, byte: u8) -> Option<MidiMessage> {
        if byte == 0xF7 {
            if matches!(self.state, ParserState::SysEx) {
                let msg = MidiMessage::SysEx(alloc::boxed::Box::new(self.sysex_buffer.clone()));
                self.sysex_buffer.clear();
                self.state = ParserState::Idle;
                return Some(msg);
            }
            self.state = ParserState::Idle;
            return None;
        }

        if byte < 0xF0 {
            self.running_status = byte;
            let status = byte & 0xF0;
            let channel = byte & 0x0F;
            self.state = Self::channel_status_to_state(status, channel);
        } else {
            self.running_status = 0;
            self.state = match byte {
                0xF0 => {
                    self.sysex_buffer.clear();
                    ParserState::SysEx
                }
                0xF1 => ParserState::MidiTimeCode,
                0xF2 => ParserState::SongPosition1,
                0xF3 => ParserState::SongSelect,
                0xC0 => ParserState::ProgramChange1 {
                    channel: byte & 0x0F,
                },
                0xF6 => {
                    self.state = ParserState::Idle;
                    return Some(MidiMessage::TuneRequest);
                }
                _ => ParserState::Idle,
            };
        }
        None
    }

    /// Maps a channel status nibble to the corresponding first-byte parser state.
    const fn channel_status_to_state(status: u8, channel: u8) -> ParserState {
        match status {
            0x90 => ParserState::NoteOn1 { channel },
            0x80 => ParserState::NoteOff1 { channel },
            0xB0 => ParserState::ControlChange1 { channel },
            0xE0 => ParserState::PitchBend1 { channel },
            0xA0 => ParserState::PolyPressure1 { channel },
            0xD0 => ParserState::ChannelPressure1 { channel },
            0xC0 => ParserState::ProgramChange1 { channel },
            _ => ParserState::Idle,
        }
    }

    /// Re-enters the appropriate state from running status when a data byte arrives while idle.
    const fn apply_running_status(&mut self) {
        if matches!(self.state, ParserState::Idle) && self.running_status >= 0x80 {
            let status = self.running_status & 0xF0;
            let channel = self.running_status & 0x0F;
            self.state = Self::channel_status_to_state(status, channel);
        }
    }

    /// Dispatches a data byte through the current parser state to produce a message.
    fn dispatch_data_byte(&mut self, byte: u8) -> Option<MidiMessage> {
        match core::mem::replace(&mut self.state, ParserState::Idle) {
            ParserState::NoteOn1 { channel } => {
                self.state = ParserState::NoteOn2 {
                    channel,
                    note: byte,
                };
                None
            }
            ParserState::NoteOn2 { channel, note } => {
                self.state = ParserState::Idle;
                Some(MidiMessage::NoteOn {
                    channel,
                    note,
                    velocity: byte,
                })
            }
            ParserState::NoteOff1 { channel } => {
                self.state = ParserState::NoteOff2 {
                    channel,
                    note: byte,
                };
                None
            }
            ParserState::NoteOff2 { channel, note } => {
                self.state = ParserState::Idle;
                Some(MidiMessage::NoteOff {
                    channel,
                    note,
                    velocity: byte,
                })
            }
            ParserState::ControlChange1 { channel } => {
                self.state = ParserState::ControlChange2 {
                    channel,
                    controller: byte,
                };
                None
            }
            ParserState::ControlChange2 {
                channel,
                controller,
            } => {
                self.state = ParserState::Idle;
                Some(MidiMessage::ControlChange {
                    channel,
                    controller,
                    value: byte,
                })
            }
            ParserState::PitchBend1 { channel } => {
                self.state = ParserState::PitchBend2 { channel, lsb: byte };
                None
            }
            ParserState::PitchBend2 { channel, lsb } => {
                self.state = ParserState::Idle;
                let value = (u16::from(byte) << 7) | u16::from(lsb);
                Some(MidiMessage::PitchBend { channel, value })
            }
            ParserState::PolyPressure1 { channel } => {
                self.state = ParserState::PolyPressure2 {
                    channel,
                    note: byte,
                };
                None
            }
            ParserState::PolyPressure2 { channel, note } => {
                self.state = ParserState::Idle;
                Some(MidiMessage::PolyPressure {
                    channel,
                    note,
                    pressure: byte,
                })
            }
            ParserState::ChannelPressure1 { channel } => {
                self.state = ParserState::Idle;
                Some(MidiMessage::ChannelPressure {
                    channel,
                    pressure: byte,
                })
            }
            ParserState::SysEx => {
                if self.sysex_buffer.push(byte).is_err() {
                    crate::logging::warn!("SysEx buffer overflow, discarding message");
                    self.sysex_buffer.clear();
                    self.state = ParserState::Idle;
                    return None;
                }
                self.state = ParserState::SysEx;
                None
            }
            ParserState::MidiTimeCode => {
                self.state = ParserState::Idle;
                Some(MidiMessage::MidiTimeCode(byte))
            }
            ParserState::SongPosition1 => {
                self.state = ParserState::SongPosition2 { lsb: byte };
                None
            }
            ParserState::SongPosition2 { lsb } => {
                self.state = ParserState::Idle;
                let value = (u16::from(byte) << 7) | u16::from(lsb);
                Some(MidiMessage::SongPositionPointer(value))
            }
            ParserState::SongSelect => {
                self.state = ParserState::Idle;
                Some(MidiMessage::SongSelect(byte))
            }
            ParserState::ProgramChange1 { channel } => {
                self.state = ParserState::Idle;
                Some(MidiMessage::ProgramChange {
                    channel,
                    program: byte,
                })
            }
            ParserState::Idle => None,
        }
    }
}
