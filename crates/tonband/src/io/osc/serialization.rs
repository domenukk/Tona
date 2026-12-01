//! OSC message, bundle, and packet serialization to wire format.

use alloc::{string::String, vec::Vec};

use super::types::{BUNDLE_HEADER, OscArg, OscBundle, OscMessage, OscPacket, pad4};

/// Write a null-terminated, 4-byte-padded OSC string into `buf`.
pub(crate) fn write_osc_string(buf: &mut Vec<u8>, s: &str) {
    buf.extend_from_slice(s.as_bytes());
    buf.push(0); // NUL terminator
    let padded_len = pad4(s.len() + 1);
    let pad_count = padded_len - (s.len() + 1);
    buf.extend_from_slice(&[0u8; 3][..pad_count]);
}

/// Serialize an [`OscMessage`] to its wire representation.
#[must_use]
pub fn serialize_message(msg: &OscMessage) -> Vec<u8> {
    let mut buf = Vec::with_capacity(64);

    // Address
    write_osc_string(&mut buf, &msg.address);

    // Type-tag string
    let mut type_tag = String::with_capacity(msg.args.len() + 1);
    type_tag.push(',');
    for arg in &msg.args {
        match arg {
            OscArg::Int(_) => type_tag.push('i'),
            OscArg::Float(_) => type_tag.push('f'),
            OscArg::Str(_) => type_tag.push('s'),
            OscArg::Blob(_) => type_tag.push('b'),
        }
    }
    write_osc_string(&mut buf, &type_tag);

    // Arguments
    for arg in &msg.args {
        match arg {
            OscArg::Int(v) => buf.extend_from_slice(&v.to_be_bytes()),
            OscArg::Float(v) => buf.extend_from_slice(&v.to_be_bytes()),
            OscArg::Str(s) => write_osc_string(&mut buf, s),
            OscArg::Blob(b) => {
                buf.extend_from_slice(&(b.len() as u32).to_be_bytes());
                buf.extend_from_slice(b);
                let pad_count = pad4(b.len()) - b.len();
                buf.extend_from_slice(&[0u8; 3][..pad_count]);
            }
        }
    }

    buf
}

/// Serialize an [`OscBundle`] to its wire representation.
#[must_use]
pub fn serialize_bundle(bundle: &OscBundle) -> Vec<u8> {
    let mut buf = Vec::with_capacity(128);

    buf.extend_from_slice(BUNDLE_HEADER);
    buf.extend_from_slice(&bundle.timetag.to_bytes());

    for element in &bundle.elements {
        let elem_bytes = serialize_packet(element);
        buf.extend_from_slice(&(elem_bytes.len() as u32).to_be_bytes());
        buf.extend_from_slice(&elem_bytes);
    }

    buf
}

/// Serialize an [`OscPacket`] to its wire representation.
#[must_use]
pub fn serialize_packet(packet: &OscPacket) -> Vec<u8> {
    match packet {
        OscPacket::Message(msg) => serialize_message(msg),
        OscPacket::Bundle(bundle) => serialize_bundle(bundle),
    }
}
