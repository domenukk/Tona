//! UDP transport for sending and receiving OSC packets.

use alloc::vec::Vec;

use super::{
    parsing::parse_packet,
    serialization::{serialize_message, serialize_packet},
    types::{OscError, OscMessage, OscPacket, UDP_RECV_BUF_SIZE},
};

/// UDP sender for OSC packets.
///
/// Wraps a [`std::net::UdpSocket`] connected to a remote OSC endpoint.
#[derive(Debug)]
pub struct OscSender {
    socket: std::net::UdpSocket,
}

impl OscSender {
    /// Create a new sender bound to an ephemeral local port, targeting `dest`.
    ///
    /// `dest` is an address like `"192.168.1.42:9000"`.
    ///
    /// # Errors
    ///
    /// Returns `Err` if binding the local UDP socket fails or if connecting to
    /// `dest` fails (e.g. the address cannot be resolved).
    pub fn new(dest: &str) -> Result<Self, std::io::Error> {
        let socket = std::net::UdpSocket::bind("0.0.0.0:0")?;
        socket.connect(dest)?;
        Ok(Self { socket })
    }

    /// Send an [`OscPacket`] over UDP.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the underlying socket send fails.
    pub fn send(&self, packet: &OscPacket) -> Result<usize, std::io::Error> {
        let bytes = serialize_packet(packet);
        self.socket.send(&bytes)
    }

    /// Send an [`OscMessage`] over UDP (convenience wrapper).
    ///
    /// # Errors
    ///
    /// Returns `Err` if the underlying socket send fails.
    pub fn send_message(&self, msg: &OscMessage) -> Result<usize, std::io::Error> {
        let bytes = serialize_message(msg);
        self.socket.send(&bytes)
    }
}

/// UDP receiver for OSC packets.
///
/// Wraps a non-blocking [`std::net::UdpSocket`] that listens for incoming
/// OSC data.
#[derive(Debug)]
pub struct OscReceiver {
    socket: std::net::UdpSocket,
    buf: Vec<u8>,
}

impl OscReceiver {
    /// Bind to `addr` (e.g. `"0.0.0.0:9000"`) in non-blocking mode.
    ///
    /// # Errors
    ///
    /// Returns `Err` if binding to `addr` fails or if the socket cannot be put
    /// into non-blocking mode.
    pub fn new(addr: &str) -> Result<Self, std::io::Error> {
        let socket = std::net::UdpSocket::bind(addr)?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            buf: alloc::vec![0u8; UDP_RECV_BUF_SIZE],
        })
    }

    /// Try to receive a single OSC packet without blocking.
    ///
    /// Returns `Ok(Some(packet))` when data was available, `Ok(None)` when
    /// there is nothing to read, or `Err` on a real I/O or parse error.
    ///
    /// # Errors
    ///
    /// Returns `Err` if an incoming packet fails to parse into an [`OscPacket`].
    pub fn try_recv(&mut self) -> Result<Option<OscPacket>, OscError> {
        match self.socket.recv(&mut self.buf) {
            Ok(n) => {
                let packet = parse_packet(&self.buf[..n])?;
                Ok(Some(packet))
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => {
                crate::logging::error!("OSC recv error: {e}");
                Ok(None)
            }
        }
    }
}
