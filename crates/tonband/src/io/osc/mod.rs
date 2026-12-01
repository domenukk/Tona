//! Open Sound Control (OSC 1.0) protocol implementation.
//!
//! Provides message encoding/decoding, bundle support with NTP timetags,
//! address pattern matching with wildcards, and UDP transport.
//!
//! # Wire format
//!
//! All values are **big-endian** and **4-byte aligned**. Strings and blobs are
//! padded with null bytes to the next 4-byte boundary.
//!
//! # Feature gates
//!
//! The core types and parsing work with `alloc` only. UDP transport
//! (`OscSender`, `OscReceiver`) and `OscNode` require the `osc` feature
//! (which implies `std`).

/// OSC node that bridges OSC messages to engine parameters.
pub mod node;
/// OSC message and bundle parsing from raw byte slices.
pub mod parsing;
/// OSC address pattern matching (OSC 1.0 §6).
pub mod pattern;
/// OSC message, bundle, and packet serialization to wire format.
pub mod serialization;
/// UDP transport for sending and receiving OSC packets.
pub mod transport;
/// Core OSC types, errors, and constants.
pub mod types;

// Re-export all public items for backward compatibility.
pub use node::*;
pub use parsing::*;
pub use pattern::*;
pub use serialization::*;
pub use transport::*;
pub use types::*;

#[cfg(test)]
mod tests {
    use serialization::write_osc_string;

    use super::*;

    // ---- serialization + parsing ------------------------------------------

    #[test]
    fn parse_int_message() {
        let msg = OscMessage {
            address: String::from("/test"),
            args: vec![OscArg::Int(42)],
        };
        let bytes = serialize_message(&msg);
        let parsed = parse_message(&bytes).expect("parse failed");
        assert_eq!(parsed.address, "/test");
        assert_eq!(parsed.args, vec![OscArg::Int(42)]);
    }

    #[test]
    fn parse_float_message() {
        let msg = OscMessage {
            address: String::from("/volume"),
            args: vec![OscArg::Float(0.75)],
        };
        let bytes = serialize_message(&msg);
        let parsed = parse_message(&bytes).expect("parse failed");
        assert_eq!(parsed.address, "/volume");
        assert_eq!(parsed.args, vec![OscArg::Float(0.75)]);
    }

    #[test]
    fn parse_string_message() {
        let msg = OscMessage {
            address: String::from("/name"),
            args: vec![OscArg::Str(String::from("hello"))],
        };
        let bytes = serialize_message(&msg);
        let parsed = parse_message(&bytes).expect("parse failed");
        assert_eq!(parsed.address, "/name");
        assert_eq!(parsed.args, vec![OscArg::Str(String::from("hello"))]);
    }

    #[test]
    fn parse_blob_message() {
        let blob_data = vec![0xDE, 0xAD, 0xBE, 0xEF, 0x42];
        let msg = OscMessage {
            address: String::from("/data"),
            args: vec![OscArg::Blob(blob_data.clone())],
        };
        let bytes = serialize_message(&msg);
        let parsed = parse_message(&bytes).expect("parse failed");
        assert_eq!(parsed.address, "/data");
        assert_eq!(parsed.args, vec![OscArg::Blob(blob_data)]);
    }

    #[test]
    fn parse_multi_arg_message() {
        let msg = OscMessage {
            address: String::from("/multi"),
            args: vec![
                OscArg::Int(1),
                OscArg::Float(2.5),
                OscArg::Str(String::from("abc")),
                OscArg::Blob(vec![0x01, 0x02]),
            ],
        };
        let bytes = serialize_message(&msg);
        let parsed = parse_message(&bytes).expect("parse failed");
        assert_eq!(parsed, msg);
    }

    // ---- round-trip -------------------------------------------------------

    #[test]
    fn roundtrip_empty_args() {
        let msg = OscMessage {
            address: String::from("/ping"),
            args: vec![],
        };
        let bytes = serialize_message(&msg);
        let parsed = parse_message(&bytes).expect("parse failed");
        assert_eq!(parsed.address, "/ping");
        assert_eq!(parsed.args.len(), 0);
    }

    #[test]
    fn roundtrip_packet_message() {
        let msg = OscMessage {
            address: String::from("/synth/filter/cutoff"),
            args: vec![OscArg::Float(0.5), OscArg::Int(100)],
        };
        let packet = OscPacket::Message(msg.clone());
        let bytes = serialize_packet(&packet);
        let parsed = parse_packet(&bytes).expect("parse failed");
        assert_eq!(parsed, OscPacket::Message(msg));
    }

    #[test]
    fn roundtrip_all_types() {
        let msg = OscMessage {
            address: String::from("/all"),
            args: vec![
                OscArg::Int(-1),
                OscArg::Float(core::f32::consts::PI),
                OscArg::Str(String::from("test string with spaces")),
                OscArg::Blob(vec![0, 1, 2, 3, 4, 5, 6, 7]),
            ],
        };
        let bytes = serialize_message(&msg);
        let parsed = parse_message(&bytes).expect("parse failed");
        assert_eq!(parsed, msg);
    }

    // ---- 4-byte alignment -------------------------------------------------

    #[test]
    fn string_alignment() {
        // A string of length 3 + NUL = 4 → already aligned, no extra padding.
        let msg = OscMessage {
            address: String::from("/abc"),
            args: vec![OscArg::Str(String::from("xyz"))],
        };
        let bytes = serialize_message(&msg);
        assert_eq!(bytes.len() % 4, 0);
        let parsed = parse_message(&bytes).expect("parse");
        assert_eq!(parsed, msg);

        // A string of length 1 + NUL = 2 → pad to 4.
        let msg2 = OscMessage {
            address: String::from("/x"),
            args: vec![OscArg::Str(String::from("a"))],
        };
        let bytes2 = serialize_message(&msg2);
        assert_eq!(bytes2.len() % 4, 0);
        let parsed2 = parse_message(&bytes2).expect("parse");
        assert_eq!(parsed2, msg2);
    }

    #[test]
    fn blob_alignment() {
        // Blob of 5 bytes → padded to 8.
        let msg = OscMessage {
            address: String::from("/b"),
            args: vec![OscArg::Blob(vec![1, 2, 3, 4, 5])],
        };
        let bytes = serialize_message(&msg);
        assert_eq!(bytes.len() % 4, 0);
        let parsed = parse_message(&bytes).expect("parse");
        assert_eq!(parsed, msg);
    }

    // ---- bundle parsing ---------------------------------------------------

    #[test]
    fn bundle_immediate() {
        let inner = OscMessage {
            address: String::from("/osc/ping"),
            args: vec![OscArg::Int(1)],
        };
        let bundle = OscBundle {
            timetag: OscTimetag::IMMEDIATELY,
            elements: vec![OscPacket::Message(inner)],
        };
        let bytes = serialize_bundle(&bundle);
        let parsed = parse_packet(&bytes).expect("parse failed");
        match &parsed {
            OscPacket::Bundle(b) => {
                assert!(b.timetag.is_immediate());
                assert_eq!(b.elements.len(), 1);
            }
            OscPacket::Message(_) => panic!("expected bundle"),
        }
        assert_eq!(parsed, OscPacket::Bundle(bundle));
    }

    #[test]
    fn bundle_with_timetag() {
        let tt = OscTimetag {
            seconds: 3_906_301_892,
            fractional: 2_147_483_648,
        };
        let bundle = OscBundle {
            timetag: tt,
            elements: vec![OscPacket::Message(OscMessage {
                address: String::from("/tempo"),
                args: vec![OscArg::Float(120.0)],
            })],
        };
        let bytes = serialize_bundle(&bundle);
        let parsed = parse_packet(&bytes).expect("parse failed");
        assert_eq!(parsed, OscPacket::Bundle(bundle));
    }

    #[test]
    fn nested_bundle() {
        let inner_msg = OscMessage {
            address: String::from("/inner"),
            args: vec![OscArg::Int(99)],
        };
        let inner_bundle = OscBundle {
            timetag: OscTimetag::IMMEDIATELY,
            elements: vec![OscPacket::Message(inner_msg)],
        };
        let outer_bundle = OscBundle {
            timetag: OscTimetag {
                seconds: 100,
                fractional: 0,
            },
            elements: vec![
                OscPacket::Bundle(inner_bundle),
                OscPacket::Message(OscMessage {
                    address: String::from("/outer"),
                    args: vec![],
                }),
            ],
        };
        let bytes = serialize_bundle(&outer_bundle);
        let parsed = parse_packet(&bytes).expect("parse failed");
        assert_eq!(parsed, OscPacket::Bundle(outer_bundle));
    }

    // ---- address pattern matching -----------------------------------------

    #[test]
    fn pattern_exact_match() {
        assert!(osc_pattern_match("/foo/bar", "/foo/bar"));
        assert!(!osc_pattern_match("/foo/bar", "/foo/baz"));
    }

    #[test]
    fn pattern_star_wildcard() {
        assert!(osc_pattern_match("/foo/*", "/foo/bar"));
        assert!(osc_pattern_match("/foo/*", "/foo/baz"));
        assert!(osc_pattern_match("/*", "/anything"));
        assert!(osc_pattern_match("/*/bar", "/foo/bar"));
        assert!(!osc_pattern_match("/foo/*", "/bar/baz"));
    }

    #[test]
    fn pattern_question_mark() {
        assert!(osc_pattern_match("/foo/ba?", "/foo/bar"));
        assert!(osc_pattern_match("/foo/ba?", "/foo/baz"));
        assert!(!osc_pattern_match("/foo/ba?", "/foo/ba"));
        assert!(!osc_pattern_match("/foo/ba?", "/foo/bars"));
    }

    #[test]
    fn pattern_char_class() {
        assert!(osc_pattern_match("/foo/[abc]", "/foo/a"));
        assert!(osc_pattern_match("/foo/[abc]", "/foo/b"));
        assert!(!osc_pattern_match("/foo/[abc]", "/foo/d"));
    }

    #[test]
    fn pattern_char_class_negated() {
        assert!(osc_pattern_match("/foo/[!abc]", "/foo/d"));
        assert!(!osc_pattern_match("/foo/[!abc]", "/foo/a"));
    }

    #[test]
    fn pattern_char_class_range() {
        assert!(osc_pattern_match("/ch/[0-9]", "/ch/5"));
        assert!(!osc_pattern_match("/ch/[0-9]", "/ch/a"));
    }

    #[test]
    fn pattern_alternatives() {
        assert!(osc_pattern_match("/foo/{bar,baz}", "/foo/bar"));
        assert!(osc_pattern_match("/foo/{bar,baz}", "/foo/baz"));
        assert!(!osc_pattern_match("/foo/{bar,baz}", "/foo/qux"));
    }

    #[test]
    fn pattern_combined() {
        assert!(osc_pattern_match("/synth/*/[a-z]??", "/synth/osc1/cut"));
        assert!(!osc_pattern_match("/synth/*/[a-z]??", "/synth/osc1/CUT"));
    }

    #[test]
    fn pattern_star_at_end() {
        assert!(osc_pattern_match("/a*", "/abcdef"));
        assert!(osc_pattern_match("/a*", "/a"));
    }

    #[test]
    fn pattern_empty() {
        assert!(osc_pattern_match("", ""));
        assert!(!osc_pattern_match("", "/foo"));
        assert!(!osc_pattern_match("/foo", ""));
    }

    // ---- edge cases -------------------------------------------------------

    #[test]
    fn empty_packet_error() {
        assert_eq!(parse_packet(&[]), Err(OscError::PacketTooShort));
    }

    #[test]
    fn message_with_no_args_just_address() {
        // Manually construct: address "/x\0\0" + type-tag ",\0\0\0"
        let mut bytes = Vec::new();
        write_osc_string(&mut bytes, "/x");
        write_osc_string(&mut bytes, ",");
        let parsed = parse_message(&bytes).expect("parse");
        assert_eq!(parsed.address, "/x");
        assert_eq!(parsed.args.len(), 0);
    }

    #[test]
    fn timetag_immediately() {
        let tt = OscTimetag::IMMEDIATELY;
        assert!(tt.is_immediate());
        let bytes = tt.to_bytes();
        let decoded = OscTimetag::from_bytes(&bytes).expect("decode");
        assert_eq!(decoded, tt);
    }

    #[test]
    fn max_packet_size_enforced() {
        let huge = vec![0u8; MAX_PACKET_SIZE + 1];
        assert_eq!(parse_packet(&huge), Err(OscError::PacketTooLarge));
    }

    #[test]
    fn pad4_correctness() {
        assert_eq!(pad4(0), 0);
        assert_eq!(pad4(1), 4);
        assert_eq!(pad4(2), 4);
        assert_eq!(pad4(3), 4);
        assert_eq!(pad4(4), 4);
        assert_eq!(pad4(5), 8);
    }

    #[test]
    fn roundtrip_negative_int() {
        let msg = OscMessage {
            address: "/neg".to_string(),
            args: vec![OscArg::Int(-12345)],
        };
        let bytes = serialize_message(&msg);
        let parsed = parse_message(&bytes).expect("parse");
        assert_eq!(parsed, msg);
    }

    #[test]
    fn roundtrip_empty_blob() {
        let msg = OscMessage {
            address: "/empty_blob".to_string(),
            args: vec![OscArg::Blob(vec![])],
        };
        let bytes = serialize_message(&msg);
        assert_eq!(bytes.len() % 4, 0);
        let parsed = parse_message(&bytes).expect("parse");
        assert_eq!(parsed, msg);
    }

    #[test]
    fn roundtrip_empty_string() {
        let msg = OscMessage {
            address: "/empty_str".to_string(),
            args: vec![OscArg::Str(String::new())],
        };
        let bytes = serialize_message(&msg);
        assert_eq!(bytes.len() % 4, 0);
        let parsed = parse_message(&bytes).expect("parse");
        assert_eq!(parsed, msg);
    }

    #[test]
    fn bundle_empty_elements() {
        let bundle = OscBundle {
            timetag: OscTimetag::IMMEDIATELY,
            elements: vec![],
        };
        let bytes = serialize_bundle(&bundle);
        let parsed = parse_packet(&bytes).expect("parse");
        assert_eq!(parsed, OscPacket::Bundle(bundle));
    }

    #[test]
    fn bundle_multiple_messages() {
        let bundle = OscBundle {
            timetag: OscTimetag::IMMEDIATELY,
            elements: vec![
                OscPacket::Message(OscMessage {
                    address: "/a".to_string(),
                    args: vec![OscArg::Int(1)],
                }),
                OscPacket::Message(OscMessage {
                    address: "/b".to_string(),
                    args: vec![OscArg::Float(2.0)],
                }),
                OscPacket::Message(OscMessage {
                    address: "/c".to_string(),
                    args: vec![OscArg::Str("three".to_string())],
                }),
            ],
        };
        let bytes = serialize_bundle(&bundle);
        let parsed = parse_packet(&bytes).expect("parse");
        assert_eq!(parsed, OscPacket::Bundle(bundle));
    }

    #[test]
    fn truncated_int_arg_error() {
        // Build a message with type-tag "i" but only 2 bytes of arg data.
        let mut bytes = Vec::new();
        write_osc_string(&mut bytes, "/t");
        write_osc_string(&mut bytes, ",i");
        bytes.extend_from_slice(&[0x00, 0x01]); // only 2 of 4 needed bytes
        assert_eq!(parse_message(&bytes), Err(OscError::TruncatedArgument));
    }

    #[test]
    fn invalid_address_rejected() {
        // OSC messages must start with '/'
        let mut bytes = Vec::new();
        write_osc_string(&mut bytes, "noslash");
        write_osc_string(&mut bytes, ",");
        assert_eq!(parse_message(&bytes), Err(OscError::MalformedPacket));
    }

    #[test]
    fn big_endian_encoding() {
        let msg = OscMessage {
            address: "/be".to_string(),
            args: vec![OscArg::Int(0x0102_0304)],
        };
        let bytes = serialize_message(&msg);
        // Find the arg data (after address + type-tag)
        // /be\0 = 4 bytes, ,i\0\0 = 4 bytes => arg starts at byte 8
        assert_eq!(&bytes[8..12], &[0x01, 0x02, 0x03, 0x04]);
    }
}
