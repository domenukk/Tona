//! Core OSC types: arguments, messages, timetags, bundles, packets, and errors.

use alloc::{string::String, vec::Vec};

// --- Constants ---

/// The magic header that identifies an OSC bundle on the wire.
pub(crate) const BUNDLE_HEADER: &[u8; 8] = b"#bundle\0";

/// NTP timetag value meaning "process immediately".
pub(crate) const TIMETAG_IMMEDIATELY: u64 = 1;

/// Maximum OSC packet size we accept (64 KiB, matches typical UDP limits).
pub(crate) const MAX_PACKET_SIZE: usize = 65536;

/// Maximum number of OSC-to-parameter mappings in [`super::OscNode`].
pub(crate) const MAX_OSC_MAPPINGS: usize = 128;

/// Maximum receive-buffer size for the UDP socket.
pub(crate) const UDP_RECV_BUF_SIZE: usize = MAX_PACKET_SIZE;

// --- Error type ---

/// Errors produced while parsing or serializing OSC data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OscError {
    /// The packet is shorter than the minimum valid message.
    PacketTooShort,
    /// A string field is missing its null terminator.
    UnterminatedString,
    /// The type-tag string is missing or does not start with `,`.
    InvalidTypeTag,
    /// An argument could not be read (truncated data).
    TruncatedArgument,
    /// A bundle element size exceeds the remaining data.
    InvalidBundleElement,
    /// The packet exceeds `MAX_PACKET_SIZE`.
    PacketTooLarge,
    /// A nested bundle or message is malformed.
    MalformedPacket,
}

impl core::fmt::Display for OscError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::PacketTooShort => f.write_str("OSC packet too short"),
            Self::UnterminatedString => f.write_str("unterminated OSC string"),
            Self::InvalidTypeTag => f.write_str("invalid or missing OSC type tag"),
            Self::TruncatedArgument => f.write_str("truncated OSC argument"),
            Self::InvalidBundleElement => f.write_str("invalid bundle element size"),
            Self::PacketTooLarge => f.write_str("OSC packet exceeds maximum size"),
            Self::MalformedPacket => f.write_str("malformed OSC packet"),
        }
    }
}

// --- OSC argument & message types ---

/// A single OSC argument value.
#[derive(Debug, Clone, PartialEq)]
pub enum OscArg {
    /// 32-bit signed integer (`i`).
    Int(i32),
    /// 32-bit IEEE 754 float (`f`).
    Float(f32),
    /// Null-terminated string (`s`).
    Str(String),
    /// Binary blob (`b`): length-prefixed byte array.
    Blob(Vec<u8>),
}

/// A decoded OSC message (address + typed arguments).
#[derive(Debug, Clone, PartialEq)]
pub struct OscMessage {
    /// The OSC address pattern (e.g. `/synth/filter/cutoff`).
    pub address: String,
    /// Ordered list of typed arguments.
    pub args: Vec<OscArg>,
}

/// An NTP timetag consisting of seconds since 1900-01-01 and a fractional part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OscTimetag {
    /// Seconds since 1900-01-01 00:00:00 UTC.
    pub seconds: u32,
    /// Fractional second (1/2^32 of a second per unit).
    pub fractional: u32,
}

impl OscTimetag {
    /// The "immediately" timetag (`0x00000000_00000001`).
    pub const IMMEDIATELY: Self = Self {
        seconds: 0,
        fractional: 1,
    };

    /// Decode an 8-byte big-endian NTP timetag.
    pub(crate) const fn from_bytes(data: &[u8]) -> Result<Self, OscError> {
        if data.len() < 8 {
            return Err(OscError::PacketTooShort);
        }
        let seconds = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
        let fractional = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
        Ok(Self {
            seconds,
            fractional,
        })
    }

    /// Encode to 8 big-endian bytes.
    pub(crate) fn to_bytes(self) -> [u8; 8] {
        let mut buf = [0u8; 8];
        buf[..4].copy_from_slice(&self.seconds.to_be_bytes());
        buf[4..].copy_from_slice(&self.fractional.to_be_bytes());
        buf
    }

    /// Returns `true` when this timetag means "immediately" (raw value == 1).
    #[inline]
    #[must_use]
    pub const fn is_immediate(self) -> bool {
        self.seconds == 0 && self.fractional == TIMETAG_IMMEDIATELY as u32
    }
}

/// A decoded OSC bundle.
#[derive(Debug, Clone, PartialEq)]
pub struct OscBundle {
    /// When the bundle should be dispatched.
    pub timetag: OscTimetag,
    /// The bundle elements (messages and/or nested bundles).
    pub elements: Vec<OscPacket>,
}

/// Top-level OSC packet: either a single message or a bundle.
#[derive(Debug, Clone, PartialEq)]
pub enum OscPacket {
    /// A single OSC message.
    Message(OscMessage),
    /// An OSC bundle (may contain nested bundles).
    Bundle(OscBundle),
}

// --- Alignment helpers ---

/// Round `n` up to the next multiple of 4.
#[inline]
pub(crate) const fn pad4(n: usize) -> usize {
    (n + 3) & !3
}
