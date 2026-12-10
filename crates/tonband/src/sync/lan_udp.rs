//! First-party, zero-`unsafe`, `MIT OR Apache-2.0` pure-Rust UDP LAN peer clock & transport sync.
//!
//! Uses standard `std::net::UdpSocket` with local-scope IPv4 multicast (`239.255.76.75:20809`)
//! and explicit/discovered unicast targets. Real-time audio threads read only lock-free atomics
//! via [`LanSyncSharedAtomics`] — zero mutexes, zero heap allocations, and zero syscalls on the
//! socket inside audio callbacks.

use std::{
    collections::HashMap,
    fmt,
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU16, AtomicU64, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use super::link::{
    LINK_DEFAULT_BPM, LINK_DEFAULT_QUANTUM, LINK_MAX_BPM, LINK_MIN_BPM, LinkPacket, LinkSession,
    LinkSyncStatusSnapshot, LinkTimelineState, TONA_LAN_SYNC_DEFAULT_PORT, TONA_LAN_SYNC_LICENSE,
    TONA_LAN_SYNC_MAX_PACKET_BYTES, TONA_LAN_SYNC_MULTICAST_OCTETS, TONA_LAN_SYNC_PROTOCOL_ID,
};

const DEFAULT_BEACON_INTERVAL_MS: u64 = 120;
const DEFAULT_PEER_TIMEOUT_MS: u64 = 2_500;
const SOCKET_READ_TIMEOUT_MS: u64 = 25;
const MAX_TRACKED_LAN_PEERS: usize = 64;
const MICROS_PER_MILLI: f64 = 1_000.0;

/// Returns current wall-clock microseconds since [`UNIX_EPOCH`].
#[must_use]
pub fn unix_clock_micros() -> u64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => u64::try_from(d.as_micros())
            .expect("wall-clock microseconds since UNIX_EPOCH exceed u64 (~584,554 years)"),
        Err(err) => {
            trace_lan_io("unix_clock_micros", &err);
            0
        }
    }
}

fn generate_local_peer_id() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    let now = unix_clock_micros();
    let mut x = now ^ pid.rotate_left(21) ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Configuration for [`LanSyncService`].
#[derive(Debug, Clone)]
pub struct LanSyncConfig {
    pub bind_addr: SocketAddr,
    pub multicast_addr: Option<SocketAddrV4>,
    pub peer_targets: Vec<SocketAddr>,
    pub beacon_interval: Duration,
    pub peer_timeout: Duration,
    pub initial_bpm: f64,
    pub quantum: f64,
}

impl LanSyncConfig {
    /// Creates the default LAN multicast configuration bound on `0.0.0.0:<port>`.
    #[must_use]
    pub fn lan_multicast(port: u16, initial_bpm: f64) -> Self {
        let group = Ipv4Addr::from(TONA_LAN_SYNC_MULTICAST_OCTETS);
        Self {
            bind_addr: SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)),
            multicast_addr: Some(SocketAddrV4::new(group, port)),
            peer_targets: Vec::new(),
            beacon_interval: Duration::from_millis(DEFAULT_BEACON_INTERVAL_MS),
            peer_timeout: Duration::from_millis(DEFAULT_PEER_TIMEOUT_MS),
            initial_bpm: initial_bpm.clamp(LINK_MIN_BPM, LINK_MAX_BPM),
            quantum: LINK_DEFAULT_QUANTUM,
        }
    }

    /// Creates a hermetic `127.0.0.1:0` loopback configuration for deterministic tests.
    #[must_use]
    pub const fn loopback_ephemeral(initial_bpm: f64) -> Self {
        Self {
            bind_addr: SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)),
            multicast_addr: None,
            peer_targets: Vec::new(),
            beacon_interval: Duration::from_millis(30),
            peer_timeout: Duration::from_millis(1_500),
            initial_bpm: initial_bpm.clamp(LINK_MIN_BPM, LINK_MAX_BPM),
            quantum: LINK_DEFAULT_QUANTUM,
        }
    }
}

impl Default for LanSyncConfig {
    fn default() -> Self {
        Self::lan_multicast(TONA_LAN_SYNC_DEFAULT_PORT, LINK_DEFAULT_BPM)
    }
}

/// Lock-free atomic snapshot read directly by real-time audio callbacks.
#[derive(Debug)]
pub struct LanSyncSharedAtomics {
    pub enabled: AtomicBool,
    pub is_playing: AtomicBool,
    pub start_stop_sync: AtomicBool,
    pub bpm_bits: AtomicU64,
    pub quantum_bits: AtomicU64,
    pub beat_origin_bits: AtomicU64,
    pub time_origin_micros: AtomicU64,
    pub generation: AtomicU64,
    pub peer_count: AtomicUsize,
    pub avg_rtt_micros: AtomicU64,
    pub bound_port: AtomicU16,
}

/// Zero-allocation `Copy` snapshot read by real-time audio callbacks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LanSyncAudioFrame {
    pub bpm: f64,
    pub beat: f64,
    pub is_playing: bool,
    pub start_stop_sync_enabled: bool,
    pub generation: u64,
    pub peer_count: usize,
}

impl LanSyncSharedAtomics {
    /// Zero-allocation lock-free read for real-time audio callbacks.
    #[must_use]
    pub fn read_audio_frame(&self, now_micros: u64) -> LanSyncAudioFrame {
        let bpm =
            f64::from_bits(self.bpm_bits.load(Ordering::Acquire)).clamp(LINK_MIN_BPM, LINK_MAX_BPM);
        let quantum_raw = f64::from_bits(self.quantum_bits.load(Ordering::Acquire));
        let quantum = if quantum_raw.is_finite() && quantum_raw > 0.0 {
            quantum_raw
        } else {
            LINK_DEFAULT_QUANTUM
        };
        let beat_origin = f64::from_bits(self.beat_origin_bits.load(Ordering::Acquire));
        let time_origin_micros = self.time_origin_micros.load(Ordering::Acquire);
        let is_playing = self.is_playing.load(Ordering::Acquire);
        let timeline = LinkTimelineState {
            bpm,
            quantum,
            time_origin_micros,
            beat_origin: if beat_origin.is_finite() {
                beat_origin.max(0.0)
            } else {
                0.0
            },
        };
        let beat = if is_playing {
            timeline.beat_at_time(now_micros).max(0.0)
        } else {
            timeline.beat_origin
        };
        LanSyncAudioFrame {
            bpm,
            beat,
            is_playing,
            start_stop_sync_enabled: self.start_stop_sync.load(Ordering::Acquire),
            generation: self.generation.load(Ordering::Acquire),
            peer_count: self.peer_count.load(Ordering::Acquire),
        }
    }

    #[must_use]
    pub fn new(initial_bpm: f64, quantum: f64, port: u16) -> Self {
        let clamped_bpm = initial_bpm.clamp(LINK_MIN_BPM, LINK_MAX_BPM);
        let safe_quantum = if quantum.is_finite() && quantum > 0.0 {
            quantum
        } else {
            LINK_DEFAULT_QUANTUM
        };
        Self {
            enabled: AtomicBool::new(true),
            is_playing: AtomicBool::new(false),
            start_stop_sync: AtomicBool::new(true),
            bpm_bits: AtomicU64::new(clamped_bpm.to_bits()),
            quantum_bits: AtomicU64::new(safe_quantum.to_bits()),
            beat_origin_bits: AtomicU64::new(0.0_f64.to_bits()),
            time_origin_micros: AtomicU64::new(unix_clock_micros()),
            generation: AtomicU64::new(1),
            peer_count: AtomicUsize::new(0),
            avg_rtt_micros: AtomicU64::new(0),
            bound_port: AtomicU16::new(port),
        }
    }

    /// Reads the current timeline + transport snapshot without locking or allocating.
    #[must_use]
    pub fn read_status(&self, multicast_group: &str, now_micros: u64) -> LinkSyncStatusSnapshot {
        let enabled = self.enabled.load(Ordering::Acquire);
        let bpm =
            f64::from_bits(self.bpm_bits.load(Ordering::Acquire)).clamp(LINK_MIN_BPM, LINK_MAX_BPM);
        let quantum_raw = f64::from_bits(self.quantum_bits.load(Ordering::Acquire));
        let quantum = if quantum_raw.is_finite() && quantum_raw > 0.0 {
            quantum_raw
        } else {
            LINK_DEFAULT_QUANTUM
        };
        let beat_origin = f64::from_bits(self.beat_origin_bits.load(Ordering::Acquire));
        let time_origin_micros = self.time_origin_micros.load(Ordering::Acquire);
        let is_playing = self.is_playing.load(Ordering::Acquire);
        let timeline = LinkTimelineState {
            bpm,
            quantum,
            time_origin_micros,
            beat_origin: if beat_origin.is_finite() {
                beat_origin.max(0.0)
            } else {
                0.0
            },
        };
        let beat = if is_playing {
            timeline.beat_at_time(now_micros).max(0.0)
        } else {
            timeline.beat_origin
        };
        let phase_rem = beat % quantum;
        let phase = if phase_rem < 0.0 {
            phase_rem + quantum
        } else {
            phase_rem
        };
        LinkSyncStatusSnapshot {
            enabled,
            peer_count: self.peer_count.load(Ordering::Acquire),
            bpm,
            quantum,
            beat,
            phase,
            is_playing,
            start_stop_sync_enabled: self.start_stop_sync.load(Ordering::Acquire),
            generation: self.generation.load(Ordering::Acquire),
            avg_rtt_ms: self.avg_rtt_micros.load(Ordering::Acquire) as f64 / MICROS_PER_MILLI,
            port: self.bound_port.load(Ordering::Acquire),
            multicast_group: String::from(multicast_group),
            protocol: String::from(TONA_LAN_SYNC_PROTOCOL_ID),
            license: String::from(TONA_LAN_SYNC_LICENSE),
        }
    }

    fn store_from_session(&self, session: &LinkSession) {
        self.bpm_bits
            .store(session.timeline.bpm.to_bits(), Ordering::Release);
        self.quantum_bits
            .store(session.timeline.quantum.to_bits(), Ordering::Release);
        self.beat_origin_bits
            .store(session.timeline.beat_origin.to_bits(), Ordering::Release);
        self.time_origin_micros
            .store(session.timeline.time_origin_micros, Ordering::Release);
        self.is_playing.store(session.is_playing, Ordering::Release);
        self.start_stop_sync
            .store(session.start_stop_sync_enabled, Ordering::Release);
        self.peer_count
            .store(session.peers.len(), Ordering::Release);
        self.avg_rtt_micros
            .store(session.avg_rtt_micros(), Ordering::Release);
        self.generation.store(session.generation, Ordering::Release);
    }
}

struct LanWorkerState {
    session: LinkSession,
    peer_addrs: HashMap<u64, SocketAddr>,
    explicit_targets: Vec<SocketAddr>,
    multicast_addr: Option<SocketAddrV4>,
    dirty_broadcast: bool,
}

/// Active background UDP LAN peer sync daemon.
///
/// Shuts down and joins its worker thread deterministically on [`Drop`].
pub struct LanSyncService {
    local_addr: SocketAddr,
    multicast_group_label: String,
    atomics: Arc<LanSyncSharedAtomics>,
    state: Arc<Mutex<LanWorkerState>>,
    stop_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl fmt::Debug for LanSyncService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LanSyncService")
            .field("local_addr", &self.local_addr)
            .field("multicast_group", &self.multicast_group_label)
            .field("peers", &self.atomics.peer_count.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

fn lock_state(state: &Mutex<LanWorkerState>) -> std::sync::MutexGuard<'_, LanWorkerState> {
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(feature = "logging")]
fn trace_lan_io(ctx: &str, err: &dyn fmt::Display) {
    log::debug!("LAN sync {ctx}: {err}");
}

#[cfg(not(feature = "logging"))]
const fn trace_lan_io(_: &str, _: &dyn fmt::Display) {}

fn send_packet_to(socket: &UdpSocket, packet: &LinkPacket, target: SocketAddr) {
    let mut buf = [0_u8; TONA_LAN_SYNC_MAX_PACKET_BYTES];
    if let Some(len) = packet.encode_wire(&mut buf)
        && let Err(err) = socket.send_to(&buf[..len], target)
        && err.kind() != ErrorKind::WouldBlock
    {
        trace_lan_io("send_to", &err);
    }
}

fn collect_broadcast_targets_into(
    st: &LanWorkerState,
    local_addr: SocketAddr,
    targets: &mut Vec<SocketAddr>,
) {
    targets.clear();
    if let Some(mcast) = st.multicast_addr {
        targets.push(SocketAddr::V4(mcast));
    }
    for &addr in &st.explicit_targets {
        if addr != local_addr && !targets.contains(&addr) {
            targets.push(addr);
        }
    }
    for &addr in st.peer_addrs.values() {
        if addr != local_addr && !targets.contains(&addr) {
            targets.push(addr);
        }
    }
}

impl LanSyncService {
    /// Binds a UDP socket for `config` (falling back to an ephemeral port if the default LAN port
    /// is already bound by another local peer) and spawns the LAN sync background loop.
    ///
    /// # Errors
    /// Returns an `std::io::Error` if neither the requested bind address nor an ephemeral fallback
    /// socket can be created.
    pub fn start(config: LanSyncConfig) -> std::io::Result<Self> {
        let socket = match UdpSocket::bind(config.bind_addr) {
            Ok(sock) => sock,
            Err(err) if err.kind() == ErrorKind::AddrInUse && config.bind_addr.port() != 0 => {
                let fallback = SocketAddr::new(config.bind_addr.ip(), 0);
                UdpSocket::bind(fallback)?
            }
            Err(err) => return Err(err),
        };
        socket.set_read_timeout(Some(Duration::from_millis(SOCKET_READ_TIMEOUT_MS)))?;
        if let Some(mcast) = config.multicast_addr {
            if let Err(err) = socket.set_multicast_loop_v4(true) {
                trace_lan_io("set_multicast_loop_v4", &err);
            }
            if let Err(err) = socket.join_multicast_v4(mcast.ip(), &Ipv4Addr::UNSPECIFIED) {
                trace_lan_io("join_multicast_v4", &err);
            }
        }
        let local_addr = socket.local_addr()?;
        let multicast_group_label = config
            .multicast_addr
            .map_or_else(|| String::from("unicast"), |m| m.ip().to_string());
        let peer_id = generate_local_peer_id();
        let mut session = LinkSession::new(peer_id, config.initial_bpm);
        session.timeline.quantum = if config.quantum.is_finite() && config.quantum > 0.0 {
            config.quantum
        } else {
            LINK_DEFAULT_QUANTUM
        };
        session.timeline.time_origin_micros = unix_clock_micros();

        let atomics = Arc::new(LanSyncSharedAtomics::new(
            session.timeline.bpm,
            session.timeline.quantum,
            local_addr.port(),
        ));
        atomics.store_from_session(&session);

        let state = Arc::new(Mutex::new(LanWorkerState {
            session,
            peer_addrs: HashMap::new(),
            explicit_targets: config.peer_targets,
            multicast_addr: config.multicast_addr,
            dirty_broadcast: true,
        }));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let worker_atomics = Arc::clone(&atomics);
        let worker_state = Arc::clone(&state);
        let worker_stop = Arc::clone(&stop_flag);
        let beacon_interval = config.beacon_interval.max(Duration::from_millis(10));
        let peer_timeout_micros =
            u64::try_from(config.peer_timeout.as_micros()).unwrap_or(2_500_000);

        let worker = thread::Builder::new()
            .name(String::from("tona-lan-sync"))
            .spawn(move || {
                let mut rx_buf = [0_u8; 256];
                let mut targets_scratch: Vec<SocketAddr> =
                    Vec::with_capacity(MAX_TRACKED_LAN_PEERS + 2);
                let mut active_ids_scratch: Vec<u64> = Vec::with_capacity(MAX_TRACKED_LAN_PEERS);
                let mut last_beacon = Instant::now()
                    .checked_sub(beacon_interval)
                    .unwrap_or_else(Instant::now);
                while !worker_stop.load(Ordering::Acquire) {
                    match socket.recv_from(&mut rx_buf) {
                        Ok((len, src_addr)) => {
                            if let Some(pkt) = LinkPacket::decode_wire(&rx_buf[..len]) {
                                let now = unix_clock_micros();
                                let sender = match &pkt {
                                    LinkPacket::Ping { sender_id, .. }
                                    | LinkPacket::Pong { sender_id, .. }
                                    | LinkPacket::TimelineSync { sender_id, .. }
                                    | LinkPacket::TransportTimelineSync { sender_id, .. } => {
                                        *sender_id
                                    }
                                };
                                let reply = {
                                    let mut st = lock_state(&worker_state);
                                    if sender != st.session.local_peer_id
                                        && (st.peer_addrs.contains_key(&sender)
                                            || st.peer_addrs.len() < MAX_TRACKED_LAN_PEERS)
                                    {
                                        st.peer_addrs.insert(sender, src_addr);
                                    }
                                    let out = st.session.handle_packet(pkt, now);
                                    worker_atomics.store_from_session(&st.session);
                                    out
                                };
                                if let Some(pong) = reply {
                                    send_packet_to(&socket, &pong, src_addr);
                                }
                            }
                        }
                        Err(err)
                            if matches!(
                                err.kind(),
                                ErrorKind::WouldBlock
                                    | ErrorKind::TimedOut
                                    | ErrorKind::Interrupted
                            ) => {}
                        Err(err) => {
                            trace_lan_io("recv_from", &err);
                        }
                    }

                    let elapsed = last_beacon.elapsed();
                    let (should_send, ping_pkt, beacon_pkt) = {
                        let mut st = lock_state(&worker_state);
                        let now = unix_clock_micros();
                        let prev_len = st.session.peers.len();
                        st.session.prune_stale_peers(now, peer_timeout_micros);
                        if st.session.peers.len() != prev_len {
                            active_ids_scratch.clear();
                            active_ids_scratch.extend(st.session.peers.iter().map(|p| p.peer_id));
                            st.peer_addrs
                                .retain(|id, _| active_ids_scratch.contains(id));
                            worker_atomics.store_from_session(&st.session);
                        }
                        if st.dirty_broadcast || elapsed >= beacon_interval {
                            st.dirty_broadcast = false;
                            let ping = LinkPacket::Ping {
                                sender_id: st.session.local_peer_id,
                                client_send_time_micros: now,
                            };
                            let beacon = st.session.create_transport_beacon();
                            collect_broadcast_targets_into(&st, local_addr, &mut targets_scratch);
                            drop(st);
                            (true, Some(ping), Some(beacon))
                        } else {
                            drop(st);
                            (false, None, None)
                        }
                    };
                    if should_send {
                        last_beacon = Instant::now();
                        if let (Some(ping), Some(beacon)) = (ping_pkt, beacon_pkt) {
                            for &target in &targets_scratch {
                                send_packet_to(&socket, &ping, target);
                                send_packet_to(&socket, &beacon, target);
                            }
                        }
                    }
                }
            })?;

        Ok(Self {
            local_addr,
            multicast_group_label,
            atomics,
            state,
            stop_flag,
            worker: Some(worker),
        })
    }

    /// Returns the actual bound local UDP socket address.
    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Returns the lock-free atomic snapshot handle for real-time audio callbacks.
    #[must_use]
    pub fn atomics(&self) -> Arc<LanSyncSharedAtomics> {
        Arc::clone(&self.atomics)
    }

    /// Adds an explicit unicast peer target address (useful for cross-subnet or loopback sync).
    pub fn add_peer_target(&self, addr: SocketAddr) {
        let mut st = lock_state(&self.state);
        if addr != self.local_addr && !st.explicit_targets.contains(&addr) {
            st.explicit_targets.push(addr);
            st.dirty_broadcast = true;
        }
    }

    /// Publishes a local tempo change and queues an immediate LAN beacon broadcast.
    pub fn publish_tempo(&self, bpm: f64) {
        if !bpm.is_finite() {
            return;
        }
        let now = unix_clock_micros();
        let mut st = lock_state(&self.state);
        let clamped = bpm.clamp(LINK_MIN_BPM, LINK_MAX_BPM);
        if (st.session.timeline.bpm - clamped).abs() < 1e-4 {
            return;
        }
        st.session.set_tempo(clamped, now);
        st.dirty_broadcast = true;
        self.atomics.store_from_session(&st.session);
    }

    /// Publishes a local play/stop, beat anchor, and tempo change atomically.
    pub fn publish_transport(&self, is_playing: bool, beat: f64, bpm: f64) {
        if !bpm.is_finite() || !beat.is_finite() {
            return;
        }
        let now = unix_clock_micros();
        let mut st = lock_state(&self.state);
        st.session
            .set_transport_state(is_playing, beat.max(0.0), bpm, now);
        st.dirty_broadcast = true;
        self.atomics.store_from_session(&st.session);
    }

    /// Returns a strongly-typed snapshot of current LAN sync status.
    #[must_use]
    pub fn status_snapshot(&self) -> LinkSyncStatusSnapshot {
        self.atomics
            .read_status(&self.multicast_group_label, unix_clock_micros())
    }
}

impl Drop for LanSyncService {
    fn drop(&mut self) {
        self.atomics.enabled.store(false, Ordering::Release);
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.worker.take()
            && handle.join().is_err()
        {
            trace_lan_io("worker_join", &"LAN sync background thread panicked");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_codec_roundtrips_and_rejects_malformed_packets() {
        let mut buf = [0_u8; TONA_LAN_SYNC_MAX_PACKET_BYTES];
        let pkt = LinkPacket::TransportTimelineSync {
            sender_id: 0xDEAD_BEEF_1234_5678,
            timeline: LinkTimelineState::new(132.5, 4.0, 9_876_543, 12.25),
            generation: 7,
            is_playing: true,
            start_stop_sync_enabled: true,
        };
        let n = pkt.encode_wire(&mut buf).expect("encode transport beacon");
        assert_eq!(n, 58);
        assert_eq!(LinkPacket::decode_wire(&buf[..n]), Some(pkt));

        // Corrupt magic
        let mut bad_magic = buf;
        bad_magic[0] = b'X';
        assert_eq!(LinkPacket::decode_wire(&bad_magic[..n]), None);

        // Truncated frame
        assert_eq!(LinkPacket::decode_wire(&buf[..n - 1]), None);

        // NaN BPM rejected
        let mut nan_bpm = buf;
        nan_bpm[25..33].copy_from_slice(&f64::NAN.to_bits().to_le_bytes());
        assert_eq!(LinkPacket::decode_wire(&nan_bpm[..n]), None);
    }

    #[test]
    fn two_real_udp_peers_discover_and_converge_tempo_and_transport() {
        let peer_a =
            LanSyncService::start(LanSyncConfig::loopback_ephemeral(120.0)).expect("start peer A");
        let peer_b =
            LanSyncService::start(LanSyncConfig::loopback_ephemeral(120.0)).expect("start peer B");
        peer_a.add_peer_target(peer_b.local_addr());
        peer_b.add_peer_target(peer_a.local_addr());

        peer_a.publish_transport(true, 4.0, 134.0);

        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            let snap_b = peer_b.status_snapshot();
            if snap_b.peer_count >= 1
                && (snap_b.bpm - 134.0).abs() < 0.01
                && snap_b.is_playing
                && snap_b.beat >= 4.0
            {
                assert_eq!(snap_b.protocol, TONA_LAN_SYNC_PROTOCOL_ID);
                assert_eq!(snap_b.license, TONA_LAN_SYNC_LICENSE);
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!(
            "Peer B did not converge to Peer A within 2s: {:?}",
            peer_b.status_snapshot()
        );
    }
}
