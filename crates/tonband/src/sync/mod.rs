//! Distributed Synchronization, First-Party UDP LAN Peer Sync (`MIT OR Apache-2.0`),
//! and Clock Management.

#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
pub mod lan_udp;
pub mod link;

#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
pub use lan_udp::{LanSyncConfig, LanSyncService, LanSyncSharedAtomics, unix_clock_micros};
pub use link::{
    LINK_DEFAULT_BPM, LINK_DEFAULT_QUANTUM, LINK_DEFAULT_UDP_PORT, LINK_MAX_BPM, LINK_MIN_BPM,
    LinkPacket, LinkPeerNode, LinkSession, LinkSyncStatusSnapshot, LinkTimelineState,
    TONA_LAN_SYNC_DEFAULT_PORT, TONA_LAN_SYNC_LICENSE, TONA_LAN_SYNC_MAX_PACKET_BYTES,
    TONA_LAN_SYNC_MULTICAST_OCTETS, TONA_LAN_SYNC_PROTOCOL_ID, TONA_LAN_SYNC_WIRE_MAGIC,
};
