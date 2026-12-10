use alloc::{string::String, vec::Vec};
use std::{io::Write, net::TcpStream, thread};

use audio_engine_macros::audio_node;
use base64::{Engine as _, engine::general_purpose::STANDARD as b64};
use serde::{Deserialize, Serialize};

use crate::graph::{AudioBufferPool, ProcessContext};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BroadcastFormat {
    #[default]
    Mp3,
    Ogg,
}

#[audio_node]
#[node(
    name = "Broadcaster",
    doc = "docs/modules/broadcaster.md",
    generate_state,
    has_messages
)]
#[inputs(in_signal(Audio, required, doc = "Audio input signal to broadcast."))]
#[outputs(out(Audio, required, doc = "Passthrough stereo audio output."))]
/// Streams audio to an Icecast-compatible server.
///
/// # Security
/// The connection to the Icecast server uses **unencrypted TCP**.
/// The password is transmitted as a Base64-encoded HTTP header, which
/// provides no confidentiality.  Use only on trusted networks.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct BroadcasterNode {
    pub server_address: String,
    pub mount_point: String,
    /// The Icecast source password.  Skipped during serialization to avoid
    /// persisting credentials in preset files.
    // SECURITY: This password is sent over plaintext TCP (Base64, not
    // encrypted).  Do not use on untrusted networks.
    #[serde(skip)]
    pub password: String,
    pub format: BroadcastFormat,
    #[serde(skip)]
    pub tx: Option<crate::graph::SendProducer<f32>>,
    #[serde(skip)]
    pub connected: bool,
}

// SAFETY: BroadcasterNode's `SendProducer` is only written during `process()` on the audio thread; the consumer runs on a dedicated I/O thread.
unsafe impl Send for BroadcasterNode {}
// SAFETY: The only interior-mutable field, `SendProducer`, is written solely from
// the audio thread inside `process()`; no `&BroadcasterNode` method exposes shared
// mutable state, so sharing references across threads is sound.
unsafe impl Sync for BroadcasterNode {}

/// Runs the Icecast streaming thread: connects, sends headers, and streams audio.
fn run_broadcast_thread(
    mut rx: crate::graph::SendConsumer<f32>,
    server_address: &str,
    mount_point: &str,
    password: &str,
    format: BroadcastFormat,
) {
    let mut stream = match TcpStream::connect(server_address) {
        Ok(s) => s,
        Err(e) => {
            crate::logging::error!("Broadcaster failed to connect: {e}");
            return;
        }
    };

    if !send_icecast_headers(&mut stream, mount_point, password, format) {
        return;
    }

    stream_audio_loop(&mut rx, &mut stream, format);
}

/// Sends Icecast SOURCE headers. Returns false if the write failed.
fn send_icecast_headers(
    stream: &mut TcpStream,
    mount_point: &str,
    password: &str,
    format: BroadcastFormat,
) -> bool {
    let auth_str = alloc::format!("source:{password}");
    let auth = b64.encode(auth_str);
    let content_type = match format {
        BroadcastFormat::Mp3 => "audio/mpeg",
        BroadcastFormat::Ogg => "application/ogg",
    };

    let request = alloc::format!(
        "SOURCE /{mount_point} HTTP/1.0\r\n\
         Authorization: Basic {auth}\r\n\
         User-Agent: Tona Broadcaster\r\n\
         Content-Type: {content_type}\r\n\
         Ice-Name: Tona Master Mix\r\n\
         Ice-Public: 1\r\n\
         \r\n"
    );

    if let Err(e) = stream.write_all(request.as_bytes()) {
        crate::logging::error!("Broadcaster failed to send headers: {e}");
        return false;
    }
    true
}

/// Main streaming loop: reads audio from the ring buffer and sends it to the server.
fn stream_audio_loop(
    rx: &mut crate::graph::SendConsumer<f32>,
    stream: &mut TcpStream,
    format: BroadcastFormat,
) {
    let mut temp_buf = vec![0.0f32; 4096];

    #[cfg(not(all(feature = "mp3", not(target_os = "none"))))]
    if format == BroadcastFormat::Mp3 {
        crate::logging::warn!(
            "MP3 broadcast format requested without `mp3` feature; streaming raw f32 PCM"
        );
    }

    #[cfg(all(feature = "mp3", not(target_os = "none")))]
    let mut mp3_encoder = create_mp3_encoder();

    while let Ok(chunk) = rx.0.read_chunk(4096) {
        let (a, b) = chunk.as_slices();
        let count = a.len() + b.len();
        if count == 0 {
            thread::sleep(std::time::Duration::from_millis(5));
            continue;
        }
        temp_buf[..a.len()].copy_from_slice(a);
        temp_buf[a.len()..count].copy_from_slice(b);
        chunk.commit_all();

        let valid_slice = &temp_buf[..count];

        #[cfg(all(feature = "mp3", not(target_os = "none")))]
        if format == BroadcastFormat::Mp3 {
            if !encode_and_send_mp3(&mut mp3_encoder, valid_slice, stream) {
                break;
            }
            continue;
        }

        let bytes: &[u8] = bytemuck::cast_slice(valid_slice);
        if let Err(err) = stream.write_all(bytes) {
            crate::logging::error!("Broadcaster TCP write failed: {err}");
            break;
        }
    }
}

/// Target average bitrate (kbps) for live streaming MP3 broadcasts.
/// Setting `vbr_quality: Some(...)` keeps `rusty_mp3` in causal per-frame
/// streaming mode rather than banking reservoir frames until EOF.
#[cfg(all(feature = "mp3", not(target_os = "none")))]
const BROADCAST_MP3_TARGET_KBPS: f32 = 128.0;

#[cfg(all(feature = "mp3", not(target_os = "none")))]
const BROADCAST_MP3_BITRATE_KBPS: u32 = 128;

#[cfg(all(feature = "mp3", not(target_os = "none")))]
const BROADCAST_MP3_CHANNELS: u16 = 2;

/// Creates a pure-Rust streaming MP3 encoder for broadcasting.
#[cfg(all(feature = "mp3", not(target_os = "none")))]
fn create_mp3_encoder() -> rusty_mp3::Mp3Encoder {
    rusty_mp3::Mp3Encoder::new(rusty_mp3::Mp3EncoderConfig {
        bitrate_kbps: BROADCAST_MP3_BITRATE_KBPS,
        vbr_quality: Some(BROADCAST_MP3_TARGET_KBPS),
    })
}

/// Encodes a PCM slice to MP3 frames and writes them immediately to `stream`.
#[cfg(all(feature = "mp3", not(target_os = "none")))]
fn encode_and_send_mp3(
    encoder: &mut rusty_mp3::Mp3Encoder,
    samples: &[f32],
    stream: &mut TcpStream,
) -> bool {
    let sample_rate = crate::constants::DEFAULT_SAMPLE_RATE as u32;
    if let Err(err) = encoder.push_pcm_f32(samples, BROADCAST_MP3_CHANNELS, sample_rate) {
        crate::logging::error!("Broadcaster MP3 encode error: {err}");
        return false;
    }

    loop {
        match encoder.next_packet() {
            Ok(packet) => {
                if let Err(err) = stream.write_all(&packet) {
                    crate::logging::error!("Broadcaster TCP write failed: {err}");
                    return false;
                }
            }
            Err(rusty_mp3::Error::Again | rusty_mp3::Error::Eof) => return true,
            Err(err) => {
                crate::logging::error!("Broadcaster MP3 packet drain error: {err}");
                return false;
            }
        }
    }
}

impl BroadcasterNode {
    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {
        // Handle connect/disconnect messages here if needed
    }

    /// Starts the background Icecast streaming thread.
    ///
    /// The TCP connection is established asynchronously on the spawned worker
    /// thread; failures there are logged rather than propagated from here.
    ///
    /// # Errors
    /// Currently always returns `Ok(())`. The fallible return type is retained
    /// so future connection-setup logic can surface [`std::io::Error`]s without
    /// a breaking API change.
    pub fn connect(&mut self) -> Result<(), std::io::Error> {
        if self.connected {
            return Ok(());
        }

        let (raw_tx, raw_rx) = rtrb::RingBuffer::new(65536);
        let tx = crate::graph::SendProducer(raw_tx);
        let rx = crate::graph::SendConsumer(raw_rx);
        let server_address = self.server_address.clone();
        let mount_point = self.mount_point.clone();
        let password = self.password.clone();
        let format = self.format;

        thread::spawn(move || {
            run_broadcast_thread(rx, &server_address, &mount_point, &password, format);
        });

        self.tx = Some(tx);
        self.connected = true;
        Ok(())
    }

    pub fn disconnect(&mut self) {
        self.tx = None;
        self.connected = false;
    }

    pub(crate) fn process(
        &mut self,
        inputs: BroadcasterNodeInputs,
        outputs: &mut BroadcasterNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext<'_>,
    ) {
        let in_channels = match &inputs.in_signal {
            Some(b) => b.channels(),
            _ => 2,
        };

        let mut audio_buf = pool.get_audio_buffer(frames, in_channels);

        if let Some(b) = inputs.in_signal {
            let in_raw = b.as_raw();
            let out_raw = audio_buf.as_raw_mut();
            let copy_len = in_raw.len().min(out_raw.len());
            out_raw[..copy_len].copy_from_slice(&in_raw[..copy_len]);

            if self.connected
                && let Some(tx) = self.tx.as_mut()
            {
                let count = copy_len;
                if count > 0
                    && let Ok(mut chunk) = tx.0.write_chunk(count)
                {
                    let (a, b) = chunk.as_mut_slices();
                    let data = &in_raw[..copy_len];
                    if a.len() >= count {
                        a[..count].copy_from_slice(data);
                    } else {
                        a.copy_from_slice(&data[..a.len()]);
                        b[..count - a.len()].copy_from_slice(&data[a.len()..]);
                    }
                    chunk.commit_all();
                }
            }
        }

        outputs.set_out(audio_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_broadcaster_default_state() {
        let node = BroadcasterNode::default();
        assert!(!node.connected);
        assert!(node.tx.is_none());
        assert_eq!(node.server_address.len(), 0);
        assert_eq!(node.mount_point.len(), 0);
        assert_eq!(node.password.len(), 0);
        assert_eq!(node.format, BroadcastFormat::Mp3);
    }

    #[test]
    fn test_broadcast_format_variants() {
        let mp3 = BroadcastFormat::Mp3;
        let ogg = BroadcastFormat::Ogg;
        assert_ne!(mp3, ogg);
        assert_eq!(BroadcastFormat::default(), BroadcastFormat::Mp3);
    }

    #[test]
    fn test_broadcaster_disconnect_idempotent() {
        let mut node = BroadcasterNode::default();
        // Disconnecting when not connected should not panic.
        node.disconnect();
        assert!(!node.connected);
        assert!(node.tx.is_none());

        // Double disconnect is safe.
        node.disconnect();
        assert!(!node.connected);
    }

    #[test]
    fn test_broadcaster_active_voices_zero() {
        let node = BroadcasterNode::default();
        assert_eq!(node.active_voices_impl(), 0);
    }

    /// Verify that the password field is NOT included in serialized JSON output.
    /// This guards the EPIC 38 security fix: `#[serde(skip)]` on `password`.
    #[test]
    fn test_broadcaster_password_not_serialized() {
        let node = BroadcasterNode {
            password: String::from("super_secret_password"),
            server_address: String::from("192.168.1.1:8000"),
            mount_point: String::from("/stream"),
            ..BroadcasterNode::default()
        };

        let json = serde_json::to_string(&node).expect("serialization should succeed");
        assert!(
            !json.contains("super_secret_password"),
            "Password must not appear in serialized JSON: {json}"
        );
        assert!(
            !json.contains("\"password\""),
            "Password key must not appear in serialized JSON: {json}"
        );

        // Verify that other fields ARE serialized
        assert!(
            json.contains("192.168.1.1:8000"),
            "server_address should be serialized: {json}"
        );
    }

    /// Verify deserialization roundtrip: password defaults to empty after
    /// a serialize → deserialize cycle. Guards the `#[serde(skip)]` annotation.
    #[test]
    fn test_broadcaster_password_absent_after_roundtrip() {
        let node = BroadcasterNode {
            password: String::from("hunter2"),
            server_address: String::from("127.0.0.1:8000"),
            mount_point: String::from("/live"),
            ..BroadcasterNode::default()
        };

        let json = serde_json::to_string(&node).expect("serialization should succeed");

        let deserialized: BroadcasterNode =
            serde_json::from_str(&json).expect("deserialization should succeed");

        assert!(
            deserialized.password.is_empty(),
            "Password must default to empty after roundtrip, got: {:?}",
            deserialized.password,
        );
        // Other fields should survive the roundtrip.
        assert_eq!(deserialized.server_address, "127.0.0.1:8000");
        assert_eq!(deserialized.mount_point, "/live");
    }

    /// Verify that `connected` and `tx` (also `#[serde(skip)]`) are excluded
    /// from serialized output, preventing internal state leaks.
    #[test]
    fn test_broadcaster_skip_fields_not_in_json() {
        let node = BroadcasterNode::default();
        let json = serde_json::to_string(&node).expect("serialization should succeed");

        assert!(
            !json.contains("\"connected\""),
            "connected field must not appear in JSON: {json}"
        );
        assert!(
            !json.contains("\"tx\""),
            "tx field must not appear in JSON: {json}"
        );
    }

    /// Edge case: even an empty password string must not produce a password key
    /// in the JSON output.
    #[test]
    fn test_broadcaster_empty_password_not_serialized() {
        let node = BroadcasterNode::default();
        assert!(node.password.is_empty(), "Default password should be empty");

        let json = serde_json::to_string(&node).expect("serialization should succeed");
        assert!(
            !json.contains("\"password\""),
            "Password key must not appear even when empty: {json}"
        );
    }

    /// Verify that injecting a password key in JSON input does not populate the
    /// field — it is simply ignored by the deserializer.
    #[test]
    fn test_broadcaster_ignores_password_in_input_json() {
        let json_with_password = r#"{
            "server_address": "10.0.0.1:8000",
            "mount_point": "/stream",
            "password": "should_be_ignored",
            "format": "Mp3"
        }"#;

        let node: BroadcasterNode =
            serde_json::from_str(json_with_password).expect("deserialization should succeed");

        assert!(
            node.password.is_empty(),
            "Password must be empty even when present in input JSON, got: {:?}",
            node.password,
        );
        assert_eq!(node.server_address, "10.0.0.1:8000");
    }

    #[cfg(all(feature = "mp3", not(target_os = "none")))]
    #[test]
    fn broadcast_mp3_streams_frames_immediately_without_finish() {
        use std::{io::Read, net::TcpListener};

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
        let addr = listener.local_addr().expect("listener addr");
        let client_thread = thread::spawn(move || {
            let mut stream = TcpStream::connect(addr).expect("connect loopback");
            let mut encoder = create_mp3_encoder();
            let frames = 4_608usize; // 4 MPEG-1 frames (4 * 1152)
            let mut pcm = Vec::with_capacity(frames * 2);
            for i in 0..frames {
                let s = ((i as f32 * 440.0 * core::f32::consts::TAU) / 44_100.0).sin() * 0.4;
                pcm.push(s);
                pcm.push(s);
            }
            assert!(encode_and_send_mp3(&mut encoder, &pcm, &mut stream));
        });

        let (mut accepted, _) = listener.accept().expect("accept loopback");
        let mut received = Vec::new();
        accepted
            .read_to_end(&mut received)
            .expect("read streamed MP3 bytes");
        client_thread.join().expect("client thread");

        assert!(
            received.len() > 256,
            "streaming MP3 broadcaster must emit frames live without calling finish(), got {} bytes",
            received.len()
        );
        assert_eq!(received[0], 0xFF);
        assert_eq!(received[1] & 0xE0, 0xE0);
    }
}
