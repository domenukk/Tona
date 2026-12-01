use serde::{Deserialize, Serialize};

pub type MidiBuffer = crate::buffer_pool::PooledBuffer<TimedMidiEvent>;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
/// MIDI event with sample-accurate timing.
pub struct TimedMidiEvent {
    /// Delta frames within the processing block (0 to 127/255 etc).
    pub timing: u32,
    /// The actual MIDI event.
    pub event: MidiEvent,
}

impl TimedMidiEvent {
    /// Initial value for constant initialization.
    pub const INIT: Self = Self {
        timing: 0,
        event: MidiEvent::INIT,
    };
}

impl Default for TimedMidiEvent {
    fn default() -> Self {
        Self::INIT
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
/// CV event with sample-accurate timing.
pub struct TimedCvEvent {
    /// Delta frames within the processing block.
    pub timing: u32,
    /// CV 1 value (0.0 to 1.0).
    pub cv1: f32,
    /// CV 2 value (0.0 to 1.0).
    pub cv2: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
/// MIDI protocol event.
pub enum MidiEvent {
    /// Note On event.
    NoteOn {
        /// MIDI Channel (0-15).
        channel: u8,
        /// MIDI Note Number (0-127).
        note: u8,
        /// Velocity (0.0 to 1.0).
        velocity: f32,
    },
    /// Note Off event.
    NoteOff {
        /// MIDI Channel (0-15).
        channel: u8,
        /// MIDI Note Number (0-127).
        note: u8,
        /// Velocity (0.0 to 1.0).
        velocity: f32,
    },
    /// Control Change event.
    ControlChange {
        /// MIDI Channel (0-15).
        channel: u8,
        /// Controller Number (0-127).
        controller: u8,
        /// Control Value.
        value: f32,
    },
    /// Polyphonic Aftertouch.
    PolyPressure {
        /// MIDI Channel (0-15).
        channel: u8,
        /// MIDI Note Number.
        note: u8,
        /// Pressure amount (0.0 to 1.0).
        pressure: f32,
    },
    /// Channel Pressure (Aftertouch).
    ChannelPressure {
        /// MIDI Channel (0-15).
        channel: u8,
        /// Pressure amount (0.0 to 1.0).
        pressure: f32,
    },
    /// Pitch Bend.
    PitchBend {
        /// MIDI Channel (0-15).
        channel: u8,
        /// Bend value (-1.0 to 1.0).
        value: f32,
    },
    ProgramChange {
        /// MIDI Channel (0-15).
        channel: u8,
        /// Program number (0-127).
        program: u8,
    },
    /// MIDI Clock tick
    Clock,
    /// MIDI Start
    Start,
    /// MIDI Continue
    Continue,
    /// MIDI Stop
    Stop,
    /// MIDI Time Code Quarter Frame
    MidiTimeCode { msg: u8 },
    /// Song Position Pointer
    SongPositionPointer { value: u16 },
    /// Song Select
    SongSelect { song: u8 },
    /// CLAP-style Note Expression
    NoteExpression {
        channel: u8,
        note: u8,
        expression: crate::graph::NoteExpression,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CC {
    pub channel: u8,
    pub controller: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MidiBinding {
    CC(CC),
    Note { channel: u8, note: u8 },
}

impl MidiEvent {
    #[must_use]
    pub fn to_raw(&self) -> [u8; 3] {
        match self {
            Self::NoteOn {
                channel,
                note,
                velocity,
            } => [
                0x90 | (channel & 0x0F),
                *note & 0x7F,
                (*velocity * 127.0) as u8,
            ],
            Self::NoteOff {
                channel,
                note,
                velocity,
            } => [
                0x80 | (channel & 0x0F),
                *note & 0x7F,
                (*velocity * 127.0) as u8,
            ],
            Self::ControlChange {
                channel,
                controller,
                value,
            } => [
                0xB0 | (channel & 0x0F),
                *controller & 0x7F,
                (*value * 127.0) as u8,
            ],
            Self::PolyPressure {
                channel,
                note,
                pressure,
            } => [
                0xA0 | (channel & 0x0F),
                *note & 0x7F,
                (*pressure * 127.0) as u8,
            ],
            Self::ChannelPressure { channel, pressure } => {
                [0xD0 | (channel & 0x0F), (*pressure * 127.0) as u8, 0]
            }
            Self::PitchBend { channel, value } => {
                let val = ((value + 1.0) * 8192.0).clamp(0.0, 16383.0) as u16;
                [
                    0xE0 | (channel & 0x0F),
                    (val & 0x7F) as u8,
                    ((val >> 7) & 0x7F) as u8,
                ]
            }
            Self::ProgramChange { channel, program } => {
                [0xC0 | (channel & 0x0F), *program & 0x7F, 0]
            }
            Self::Clock => [0xF8, 0, 0],
            Self::Start => [0xFA, 0, 0],
            Self::Continue => [0xFB, 0, 0],
            Self::Stop => [0xFC, 0, 0],
            Self::MidiTimeCode { msg } => [0xF1, *msg, 0],
            Self::SongPositionPointer { value } => {
                [0xF2, (value & 0x7F) as u8, ((value >> 7) & 0x7F) as u8]
            }
            Self::SongSelect { song } => [0xF3, *song & 0x7F, 0],
            Self::NoteExpression { .. } => [0, 0, 0],
        }
    }

    #[must_use]
    pub fn from_raw(data: &[u8; 3]) -> Option<Self> {
        let status = data[0];
        if status < 0x80 {
            return None;
        }

        if status >= 0xF0 {
            return Self::from_raw_system_message(status, *data);
        }

        let channel = status & 0x0F;
        let cmd = status & 0xF0;
        Self::from_raw_channel_message(cmd, channel, *data)
    }

    /// Decodes system messages (status bytes 0xF0–0xFF).
    fn from_raw_system_message(status: u8, data: [u8; 3]) -> Option<Self> {
        match status {
            0xF8 => Some(Self::Clock),
            0xFA => Some(Self::Start),
            0xFB => Some(Self::Continue),
            0xFC => Some(Self::Stop),
            0xF1 => Some(Self::MidiTimeCode { msg: data[1] }),
            0xF2 => {
                let lsb = u16::from(data[1]);
                let msb = u16::from(data[2]);
                Some(Self::SongPositionPointer {
                    value: (msb << 7) | lsb,
                })
            }
            0xF3 => Some(Self::SongSelect { song: data[1] }),
            _ => None,
        }
    }

    /// Decodes channel voice messages (status nibble 0x80–0xE0).
    fn from_raw_channel_message(cmd: u8, channel: u8, data: [u8; 3]) -> Option<Self> {
        /// Normalizes a 7-bit MIDI value (0–127) to the range 0.0–1.0.
        fn norm(v: u8) -> f32 {
            f32::from(v) / 127.0
        }

        match cmd {
            0x80 => Some(Self::NoteOff {
                channel,
                note: data[1],
                velocity: norm(data[2]),
            }),
            0x90 => {
                let note = data[1];
                let vel = data[2];
                if vel == 0 {
                    Some(Self::NoteOff {
                        channel,
                        note,
                        velocity: 0.0,
                    })
                } else {
                    Some(Self::NoteOn {
                        channel,
                        note,
                        velocity: norm(vel),
                    })
                }
            }
            0xB0 => Some(Self::ControlChange {
                channel,
                controller: data[1],
                value: norm(data[2]),
            }),
            0xE0 => {
                let lsb = u16::from(data[1]);
                let msb = u16::from(data[2]);
                let val = f32::from((msb << 7) | lsb);
                let normalized_bend = (val - 8192.0) / 8192.0;
                Some(Self::PitchBend {
                    channel,
                    value: normalized_bend,
                })
            }
            0xC0 => Some(Self::ProgramChange {
                channel,
                program: data[1],
            }),
            0xA0 => Some(Self::PolyPressure {
                channel,
                note: data[1],
                pressure: norm(data[2]),
            }),
            0xD0 => Some(Self::ChannelPressure {
                channel,
                pressure: norm(data[1]),
            }),
            _ => None,
        }
    }

    /// Initial value for constant initialization.
    pub const INIT: Self = Self::NoteOff {
        channel: 0,
        note: 0,
        velocity: 0.0,
    };
}

impl Default for MidiEvent {
    fn default() -> Self {
        Self::INIT
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MidiMessage {
    Clock,
    Start,
    Continue,
    Stop,
    SystemReset,
    NoteOn {
        channel: u8,
        note: u8,
        velocity: u8,
    },
    NoteOff {
        channel: u8,
        note: u8,
        velocity: u8,
    },
    ControlChange {
        channel: u8,
        controller: u8,
        value: u8,
    },
    PitchBend {
        channel: u8,
        value: u16, // 14-bit value
    },
    PolyPressure {
        channel: u8,
        note: u8,
        pressure: u8,
    },
    ChannelPressure {
        channel: u8,
        pressure: u8,
    },
    ProgramChange {
        channel: u8,
        program: u8,
    },
    SysEx(alloc::boxed::Box<heapless::Vec<u8, 256>>),
    MidiTimeCode(u8),
    SongPositionPointer(u16),
    SongSelect(u8),
    TuneRequest,
}
