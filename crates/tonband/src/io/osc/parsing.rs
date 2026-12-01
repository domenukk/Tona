//! OSC message and bundle parsing from raw byte slices.

use alloc::{string::String, vec::Vec};

use super::types::{
    BUNDLE_HEADER, MAX_PACKET_SIZE, OscArg, OscBundle, OscError, OscMessage, OscPacket, OscTimetag,
    pad4,
};

/// Read a null-terminated, 4-byte-padded OSC string starting at `data`.
///
/// Returns `(string_value, bytes_consumed_including_padding)`.
pub(crate) fn read_osc_string(data: &[u8]) -> Result<(String, usize), OscError> {
    let nul_pos = data
        .iter()
        .position(|&b| b == 0)
        .ok_or(OscError::UnterminatedString)?;
    // NOLINT: invalid UTF-8 makes the OSC string malformed; the Utf8Error's byte-offset detail is not actionable for callers, so it maps to a single domain error.
    let s = core::str::from_utf8(&data[..nul_pos]).map_err(|_| OscError::UnterminatedString)?;
    let padded = pad4(nul_pos + 1); // include the NUL
    Ok((String::from(s), padded))
}

/// Parse a single OSC message from raw bytes.
///
/// The buffer must begin at the address pattern and extend to the end of the
/// message (or further — only the consumed bytes matter).
///
/// # Errors
/// Returns `OscError` if the buffer is empty, the address pattern is missing or
/// malformed, the type-tag string is invalid, or any argument is truncated.
pub fn parse_message(data: &[u8]) -> Result<OscMessage, OscError> {
    if data.is_empty() {
        return Err(OscError::PacketTooShort);
    }

    // --- address pattern ---
    let (address, addr_len) = read_osc_string(data)?;
    if !address.starts_with('/') {
        return Err(OscError::MalformedPacket);
    }
    let rest = &data[addr_len..];

    // --- type-tag string ---
    if rest.is_empty() {
        // Message with no type-tag and no args is technically valid in OSC 1.0.
        return Ok(OscMessage {
            address,
            args: Vec::new(),
        });
    }
    let (type_tag, tt_len) = read_osc_string(rest)?;
    if !type_tag.starts_with(',') {
        return Err(OscError::InvalidTypeTag);
    }
    let tags = &type_tag[1..]; // skip leading ','

    let args = parse_osc_arguments(data, tags, addr_len + tt_len)?;

    Ok(OscMessage { address, args })
}

/// Reads a big-endian 4-byte value from `data` at `cursor`, returning a
/// truncation error if insufficient bytes remain.
const fn read_be_bytes4(data: &[u8], cursor: usize) -> Result<[u8; 4], OscError> {
    if cursor + 4 > data.len() {
        return Err(OscError::TruncatedArgument);
    }
    Ok([
        data[cursor],
        data[cursor + 1],
        data[cursor + 2],
        data[cursor + 3],
    ])
}

/// Parses typed OSC arguments from `data` starting at `start_cursor`,
/// guided by the type-tag characters in `tags`.
fn parse_osc_arguments(
    data: &[u8],
    tags: &str,
    start_cursor: usize,
) -> Result<Vec<OscArg>, OscError> {
    let mut cursor = start_cursor;
    let mut args = Vec::with_capacity(tags.len());

    for tag in tags.bytes() {
        match tag {
            b'i' => {
                let bytes = read_be_bytes4(data, cursor)?;
                args.push(OscArg::Int(i32::from_be_bytes(bytes)));
                cursor += 4;
            }
            b'f' => {
                let bytes = read_be_bytes4(data, cursor)?;
                args.push(OscArg::Float(f32::from_be_bytes(bytes)));
                cursor += 4;
            }
            b's' => {
                let (s, consumed) = read_osc_string(&data[cursor..])?;
                args.push(OscArg::Str(s));
                cursor += consumed;
            }
            b'b' => {
                let len_bytes = read_be_bytes4(data, cursor)?;
                let blob_len = u32::from_be_bytes(len_bytes) as usize;
                cursor += 4;
                if cursor + blob_len > data.len() {
                    return Err(OscError::TruncatedArgument);
                }
                let blob = data[cursor..cursor + blob_len].to_vec();
                args.push(OscArg::Blob(blob));
                cursor += pad4(blob_len);
            }
            _ => {
                // Unknown type tag — skip gracefully.
                return Err(OscError::InvalidTypeTag);
            }
        }
    }

    Ok(args)
}

/// Parse a raw OSC packet (message or bundle) from a byte slice.
///
/// # Errors
/// Returns `OscError` if the packet exceeds `MAX_PACKET_SIZE`, is shorter than
/// the minimum size, or if the contained message or bundle fails to parse.
pub fn parse_packet(data: &[u8]) -> Result<OscPacket, OscError> {
    if data.len() > MAX_PACKET_SIZE {
        return Err(OscError::PacketTooLarge);
    }
    if data.len() < 4 {
        return Err(OscError::PacketTooShort);
    }
    if data.starts_with(BUNDLE_HEADER) {
        parse_bundle(data).map(OscPacket::Bundle)
    } else {
        parse_message(data).map(OscPacket::Message)
    }
}

/// Parse an OSC bundle from raw bytes (must start with `#bundle\0`).
fn parse_bundle(data: &[u8]) -> Result<OscBundle, OscError> {
    // header (8) + timetag (8) = 16 bytes minimum
    if data.len() < 16 {
        return Err(OscError::PacketTooShort);
    }
    let timetag = OscTimetag::from_bytes(&data[8..16])?;

    let mut cursor = 16;
    let mut elements = Vec::new();

    while cursor < data.len() {
        if cursor + 4 > data.len() {
            return Err(OscError::InvalidBundleElement);
        }
        let elem_size = u32::from_be_bytes([
            data[cursor],
            data[cursor + 1],
            data[cursor + 2],
            data[cursor + 3],
        ]) as usize;
        cursor += 4;
        if cursor + elem_size > data.len() {
            return Err(OscError::InvalidBundleElement);
        }
        let elem = parse_packet(&data[cursor..cursor + elem_size])?;
        elements.push(elem);
        cursor += elem_size;
    }

    Ok(OscBundle { timetag, elements })
}
