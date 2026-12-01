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

    #[cfg(not(all(
        feature = "mp3-lame",
        not(any(target_arch = "wasm32", target_arch = "arm"))
    )))]
    if format == BroadcastFormat::Mp3 {
        crate::logging::warn!(
            "MP3 broadcast format requested without `mp3-lame` feature; streaming raw f32 PCM"
        );
    }

    #[cfg(all(
        feature = "mp3-lame",
        not(any(target_arch = "wasm32", target_arch = "arm"))
    ))]
    let mut mp3_encoder = create_mp3_encoder();

    #[cfg(all(
        feature = "mp3-lame",
        not(any(target_arch = "wasm32", target_arch = "arm"))
    ))]
    let mut mp3_out_buffer: Vec<std::mem::MaybeUninit<u8>> = Vec::with_capacity(65536);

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

        #[cfg(all(
            feature = "mp3-lame",
            not(any(target_arch = "wasm32", target_arch = "arm"))
        ))]
        if format == BroadcastFormat::Mp3 {
            if let Some(encoder) = mp3_encoder.as_mut()
                && !encode_and_send_mp3(encoder, valid_slice, &mut mp3_out_buffer, stream)
            {
                break;
            }
            continue;
        }

        let bytes: &[u8] = bytemuck::cast_slice(valid_slice);
        if stream.write_all(bytes).is_err() {
            crate::logging::error!("Broadcaster TCP write failed");
            break;
        }
    }
}

/// Creates an MP3 encoder for broadcasting.
#[cfg(all(
    feature = "mp3-lame",
    not(any(target_arch = "wasm32", target_arch = "arm"))
))]
fn create_mp3_encoder() -> Option<mp3lame_encoder::Encoder> {
    use mp3lame_encoder::{Builder, Quality};

    let encoder = Builder::new().and_then(|mut b| {
        b.set_num_channels(2)
            .and_then(|()| b.set_sample_rate(crate::constants::DEFAULT_SAMPLE_RATE as u32))
            .and_then(|()| b.set_brate(mp3lame_encoder::Bitrate::Kbps128))
            .and_then(|()| b.set_quality(Quality::Best))
            // NOLINT: a builder configuration error is surfaced as `None` (via `?`) and logged by the caller below (`if encoder.is_none()`).
            .ok()?;
        // NOLINT: a builder configuration error is surfaced as `None` and logged by the caller below (`if encoder.is_none()`).
        b.build().ok()
    });
    if encoder.is_none() {
        crate::logging::error!("Broadcaster: failed to create MP3 encoder");
    }
    encoder
}

/// Encodes a PCM slice to MP3 and sends it. Returns false on failure.
#[cfg(all(
    feature = "mp3-lame",
    not(any(target_arch = "wasm32", target_arch = "arm"))
))]
fn encode_and_send_mp3(
    encoder: &mut mp3lame_encoder::Encoder,
    samples: &[f32],
    mp3_out_buffer: &mut Vec<std::mem::MaybeUninit<u8>>,
    stream: &mut TcpStream,
) -> bool {
    use mp3lame_encoder::InterleavedPcm;

    let input = InterleavedPcm(samples);
    let required_out_size = 7200 + (samples.len() as f64 * 1.25).ceil() as usize;
    if mp3_out_buffer.capacity() < required_out_size {
        mp3_out_buffer.reserve(required_out_size - mp3_out_buffer.len());
    }
    // SAFETY: `mp3_out_buffer` has sufficient capacity; `MaybeUninit<u8>` doesn't require init,
    // encoder reads only up to returned byte count.
    unsafe {
        mp3_out_buffer.set_len(required_out_size);
    }

    match encoder.encode(input, mp3_out_buffer) {
        Ok(written) => {
            // SAFETY: `written` bytes have been initialized by the encoder.
            // `MaybeUninit<u8>` has the same layout as `u8`.
            let bytes = unsafe {
                std::slice::from_raw_parts(mp3_out_buffer.as_ptr().cast::<u8>(), written)
            };
            if stream.write_all(bytes).is_err() {
                crate::logging::error!("Broadcaster TCP write failed");
                return false;
            }
        }
        Err(e) => {
            crate::logging::error!("Broadcaster MP3 encode error: {e:?}");
            return false;
        }
    }
    true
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
}
