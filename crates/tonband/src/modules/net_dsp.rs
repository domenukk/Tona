use std::net::UdpSocket;

use audio_engine_macros::audio_node;
use rtrb::Producer;

use crate::{
    ProcessContext,
    buffer_pool::AudioBufferPool,
    graph::{AudioBufferExt, SendProducer},
    io::external_worker::ExternalSignalEvent,
};

#[derive(Debug)]
#[audio_node]
#[node(name = "NetworkDsp", doc = "docs/modules/net_dsp.md")]
#[inputs(audio_in(Audio, required, doc = "Audio Input"))]
#[outputs(audio_out(Audio, required, doc = "Audio Output"))]
pub struct NetworkDspNode {
    pub server_addr: String,
    /// Pre-resolved remote `SocketAddr` avoiding heap allocation in real-time `process()`.
    cached_server_addr: Option<std::net::SocketAddr>,
    pub socket: Option<UdpSocket>,
    /// Pre-allocated buffer for receiving network data, reused across `process()` calls.
    recv_buf: Vec<u8>,
    /// Whether network DSP I/O is manually bypassed.
    pub is_bypassed: bool,
    /// Registered endpoint index in [`crate::io::external_worker::ExternalEndpointRegistry`].
    pub endpoint_id: u16,
    /// Lock-free SPSC ring buffer producer to [`crate::io::external_worker::ExternalIoWorker`].
    pub producer: Option<SendProducer<ExternalSignalEvent>>,
}

// SAFETY: `producer` is only mutated via `&mut self` on the audio thread.
unsafe impl Sync for NetworkDspNode {}

impl Default for NetworkDspNode {
    fn default() -> Self {
        Self {
            server_addr: "127.0.0.1:9000".to_string(),
            cached_server_addr: Self::resolve_socket_addr("127.0.0.1:9000"),
            socket: None,
            recv_buf: Vec::new(),
            is_bypassed: false,
            endpoint_id: 0,
            producer: None,
        }
    }
}

impl NetworkDspNode {
    /// Creates a `NetworkDspNode` bound to `endpoint_id` and a lock-free `rtrb::Producer`
    /// (performing zero socket syscalls on the real-time audio thread).
    #[must_use]
    pub fn with_producer(
        server_addr: String,
        endpoint_id: u16,
        producer: Option<Producer<ExternalSignalEvent>>,
    ) -> Self {
        let cached_server_addr = Self::resolve_socket_addr(&server_addr);
        Self {
            server_addr,
            cached_server_addr,
            socket: None,
            recv_buf: Vec::new(),
            is_bypassed: false,
            endpoint_id,
            producer: producer.map(SendProducer),
        }
    }

    /// Attaches or replaces the lock-free `rtrb::Producer<ExternalSignalEvent>`.
    pub fn set_producer(&mut self, producer: Option<Producer<ExternalSignalEvent>>) {
        self.producer = producer.map(SendProducer);
    }

    #[must_use]
    pub const fn subsystem_role_impl(&self) -> crate::graph::NodeSubsystemRole {
        crate::graph::NodeSubsystemRole::ExternalSignalSink
    }

    fn resolve_socket_addr(addr: &str) -> Option<std::net::SocketAddr> {
        match addr.parse::<std::net::SocketAddr>() {
            Ok(parsed) => Some(parsed),
            Err(parse_err) => match std::net::ToSocketAddrs::to_socket_addrs(addr) {
                Ok(mut iter) => iter.next(),
                Err(dns_err) => {
                    crate::logging::debug!(
                        "NetworkDsp: could not pre-resolve '{addr}' (ip: {parse_err}, dns: {dns_err})"
                    );
                    None
                }
            },
        }
    }

    /// Pre-allocates the UDP receive byte buffer and pre-resolves `server_addr` so steady-state
    /// `process()` never allocates heap memory.
    pub fn activate_impl(&mut self, _sample_rate: f64, max_frames: usize) {
        const BYTES_PER_F32: usize = core::mem::size_of::<f32>();
        let frames = max_frames.max(crate::buffer_pool::MAX_FRAMES);
        let needed_bytes = frames
            .saturating_mul(crate::buffer_pool::MAX_CHANNELS)
            .saturating_mul(BYTES_PER_F32);
        if self.recv_buf.len() < needed_bytes {
            self.recv_buf.resize(needed_bytes, 0_u8);
        }
        if self.cached_server_addr.is_none() {
            self.cached_server_addr = Self::resolve_socket_addr(&self.server_addr);
        }
    }

    #[must_use]
    pub const fn is_bypassed_impl(&self) -> bool {
        self.is_bypassed
    }

    pub const fn set_bypass_impl(&mut self, bypass: bool) {
        self.is_bypassed = bypass;
    }

    pub fn set_string_parameter_impl(&mut self, name: &str, value: &str) {
        if matches!(name, "target" | "host" | "server" | "server_addr" | "addr") {
            self.server_addr = value.to_string();
        }
    }

    #[must_use]
    pub fn new(server_addr: String) -> Self {
        use std::net::ToSocketAddrs;

        // Determine candidate bind addresses based on the target address family:
        let bind_addrs: &[&str] = match server_addr.to_socket_addrs() {
            Ok(mut addrs) => {
                if let Some(addr) = addrs.next() {
                    if addr.is_ipv6() {
                        if addr.ip().is_loopback() {
                            &["[::1]:0", "[::]:0", "0.0.0.0:0"]
                        } else {
                            &["[::]:0", "0.0.0.0:0"]
                        }
                    } else if addr.ip().is_loopback() {
                        &["127.0.0.1:0", "0.0.0.0:0"]
                    } else {
                        &["0.0.0.0:0", "127.0.0.1:0"]
                    }
                } else {
                    &["0.0.0.0:0", "127.0.0.1:0"]
                }
            }
            Err(resolve_err) => {
                crate::logging::debug!(
                    "NetDspNode: failed to resolve '{server_addr}' ({resolve_err}); binding IPv4 wildcard"
                );
                &["0.0.0.0:0", "127.0.0.1:0"]
            }
        };

        let mut socket = None;
        for &addr in bind_addrs {
            match UdpSocket::bind(addr) {
                Ok(s) => match s.set_nonblocking(true) {
                    Ok(()) => {
                        socket = Some(s);
                        break;
                    }
                    Err(e) => {
                        crate::logging::error!(
                            "NetworkDsp: failed to set non-blocking on socket bound to {addr}: {e:?}"
                        );
                    }
                },
                Err(e) => {
                    crate::logging::warn!(
                        "NetworkDsp: failed to bind UDP socket to {addr}: {e:?}, trying next fallback"
                    );
                }
            }
        }

        if socket.is_none() {
            crate::logging::error!(
                "NetworkDsp: failed to bind any UDP socket for server {server_addr}, networking disabled"
            );
        }

        let cached_server_addr = Self::resolve_socket_addr(&server_addr);
        Self {
            server_addr,
            cached_server_addr,
            socket,
            recv_buf: Vec::new(),
            is_bypassed: false,
            endpoint_id: 0,
            producer: None,
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: NetworkDspNodeInputs,
        outputs: &mut NetworkDspNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let has_input = inputs.audio_in.is_some();
        let mut out_buf = inputs
            .audio_in
            .unwrap_or_zeroed(frames, context.channels, pool);

        // Lock-free real-time fast path via ExternalIoWorker ring buffer (0 syscalls, 0 allocs)
        if let Some(prod) = self.producer.as_mut() {
            if has_input && !self.is_bypassed {
                let raw = out_buf.as_raw();
                let mut preview = [0.0_f32; 4];
                for (i, slot) in preview.iter_mut().enumerate() {
                    if let Some(&v) = raw.get(i) {
                        *slot = v * out_buf.gain;
                    }
                }
                let ev = ExternalSignalEvent::net_dsp_block(
                    context.transport.position_samples.max(0) as u64,
                    self.endpoint_id,
                    context.channels.max(1) as u8,
                    frames as u32,
                    preview,
                );
                let _pushed = crate::io::external_worker::try_push_external_signal(&mut prod.0, ev);
            }
            outputs.set_audio_out(out_buf, pool);
            return;
        }

        if self.socket.is_none() {
            outputs.set_audio_out(out_buf, pool);
            return;
        }

        if has_input {
            let raw_data = out_buf.as_raw();
            let byte_data = bytemuck::cast_slice::<f32, u8>(raw_data);

            if self.cached_server_addr.is_none() && !crate::safety::is_in_real_time_context() {
                self.cached_server_addr = Self::resolve_socket_addr(&self.server_addr);
            }
            // Send audio data using pre-resolved SocketAddr (0 heap allocations in process()).
            let Some(dest_addr) = self.cached_server_addr else {
                outputs.set_audio_out(out_buf, pool);
                return;
            };
            let Some(socket) = self.socket.as_ref() else {
                outputs.set_audio_out(out_buf, pool);
                return;
            };
            if let Err(e) = socket.send_to(byte_data, dest_addr) {
                crate::logging::warn!("Failed to send audio to DSP server: {e:?}");
                outputs.set_audio_out(out_buf, pool);
                return;
            }

            let needed_len = byte_data.len();
            if self.recv_buf.len() < needed_len {
                if crate::safety::is_in_real_time_context() {
                    outputs.set_audio_out(out_buf, pool);
                    return;
                }
                self.recv_buf.resize(needed_len, 0u8);
            }
            let recv_slice = &mut self.recv_buf[..needed_len];
            match socket.recv_from(recv_slice) {
                Ok((len, _addr)) if len == needed_len => {
                    let processed_floats = bytemuck::cast_slice::<u8, f32>(recv_slice);
                    out_buf.as_raw_mut().copy_from_slice(processed_floats);
                }
                Ok((len, _addr)) => {
                    crate::logging::warn!(
                        "NetworkDsp: received unexpected payload length from DSP server: expected {needed_len}, got {len}"
                    );
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => {
                    crate::logging::warn!("NetworkDsp: error receiving from DSP server: {e:?}");
                }
            }
        }

        outputs.set_audio_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        GraphNode,
        graph::{DataBatch, DataValue},
    };

    #[test]
    fn test_network_dsp_no_socket() {
        let mut node = NetworkDspNode {
            server_addr: "127.0.0.1:9000".to_string(),
            cached_server_addr: None,
            socket: None, // No socket means bypass
            recv_buf: Vec::new(),
            is_bypassed: false,
            endpoint_id: 0,
            producer: None,
        };
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 128;

        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut in_buf = pool.get_audio_buffer(frames, 1);
        in_buf.as_raw_mut().fill(0.5); // some audio data
        inputs.push_with_pool(DataValue::Audio(in_buf), &mut pool);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let out_value = &outputs[0];
        let audio_out = out_value.as_audio().expect("Should be audio");

        assert_eq!(audio_out.frames(), frames);
        assert_eq!(audio_out.channels(), 1);
        for &sample in audio_out.as_raw() {
            assert_eq!(
                sample, 0.5,
                "Should pass through audio unmodified when no socket"
            );
        }
    }

    #[test]
    fn test_default_constructor_has_correct_defaults() {
        let node = NetworkDspNode::default();

        assert!(
            node.server_addr == "127.0.0.1:9000",
            "Default server_addr should be 127.0.0.1:9000, got {}",
            node.server_addr
        );
        assert!(
            node.socket.is_none(),
            "Default socket should be None (not connected)"
        );
        assert!(
            node.recv_buf.is_empty(),
            "Default recv_buf should be empty, got len={}",
            node.recv_buf.len()
        );
    }

    #[test]
    fn test_no_input_passthrough_produces_zero_output() {
        // Create a node with a valid socket but provide no audio input.
        let socket = UdpSocket::bind("127.0.0.1:0").expect("Should bind UDP socket for test");
        socket
            .set_nonblocking(true)
            .expect("Should set non-blocking");

        let mut node = NetworkDspNode {
            server_addr: "127.0.0.1:9999".to_string(),
            cached_server_addr: None,
            socket: Some(socket),
            recv_buf: Vec::new(),
            is_bypassed: false,
            endpoint_id: 0,
            producer: None,
        };

        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 64;

        // Empty inputs — no audio provided.
        let inputs = DataBatch::with_capacity_and_pool(0, &mut pool);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let out_value = &outputs[0];
        let audio_out = out_value.as_audio().expect("Should be audio output");

        assert!(
            audio_out.frames() == frames,
            "Output should have {} frames, got {}",
            frames,
            audio_out.frames()
        );

        for (i, &sample) in audio_out.as_raw().iter().enumerate() {
            assert!(
                sample.abs() < f32::EPSILON,
                "No-input passthrough should produce zero at index {i}, got {sample}"
            );
        }
    }

    #[test]
    fn test_new_constructor_sets_server_addr() {
        let node = NetworkDspNode::new("192.168.1.100:8080".to_string());
        assert_eq!(
            node.server_addr, "192.168.1.100:8080",
            "Constructor should set server_addr"
        );
        // The socket should be Some if binding succeeded (expected in test env)
        assert!(
            node.socket.is_some(),
            "new() should create a bound UDP socket"
        );
        assert!(node.recv_buf.is_empty(), "recv_buf should start empty");
    }

    #[test]
    fn test_audio_passthrough_when_server_unreachable() {
        // With a valid socket but unreachable server, audio should pass through
        // unchanged (no response from server = keep original data).
        let socket = UdpSocket::bind("127.0.0.1:0").expect("Should bind");
        socket
            .set_nonblocking(true)
            .expect("Should set non-blocking");

        let mut node = NetworkDspNode {
            server_addr: "127.0.0.1:1".to_string(), // unreachable port
            cached_server_addr: None,
            socket: Some(socket),
            recv_buf: Vec::new(),
            is_bypassed: false,
            endpoint_id: 0,
            producer: None,
        };

        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 64;

        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut in_buf = pool.get_audio_buffer(frames, 1);
        // Fill with a known pattern
        for (i, sample) in in_buf.as_raw_mut().iter_mut().enumerate() {
            *sample = (i as f32) * 0.01;
        }
        inputs.push_with_pool(DataValue::Audio(in_buf), &mut pool);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let audio_out = outputs[0].as_audio().expect("Should be audio");

        // Since server is unreachable, WouldBlock on recv means original data preserved
        for (i, &sample) in audio_out.as_raw().iter().enumerate() {
            let expected = (i as f32) * 0.01;
            assert!(
                (sample - expected).abs() < f32::EPSILON,
                "Sample {i} should be {expected}, got {sample}"
            );
        }
    }
}
