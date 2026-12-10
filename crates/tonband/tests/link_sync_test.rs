#![cfg(test)]
use tonband::{
    graph::Transport,
    link_sync::LinkTransportSync,
    sync::{TONA_LAN_SYNC_LICENSE, TONA_LAN_SYNC_PROTOCOL_ID},
};

#[test]
fn test_link_sync_disabled_behavior() {
    let mut sync = LinkTransportSync::new(120.0);
    assert!(!sync.is_enabled());

    let mut transport = Transport {
        bpm: 100.0,
        position: 0.0,
        playing: false,
        ..Default::default()
    };

    sync.sync_transport(&mut transport);

    assert_eq!(transport.bpm, 100.0);
    assert_eq!(transport.position, 0.0);
    assert!(!transport.playing);
}

#[cfg(all(feature = "std", not(any(target_arch = "wasm32", target_os = "none"))))]
#[test]
fn test_link_sync_enabled_behavior() {
    let mut sync = LinkTransportSync::new(120.0);
    sync.set_enabled(true);
    assert!(sync.is_enabled());

    let snap = sync.status_snapshot();
    assert!(snap.enabled);
    assert_eq!(snap.protocol, TONA_LAN_SYNC_PROTOCOL_ID);
    assert_eq!(snap.license, TONA_LAN_SYNC_LICENSE);

    let mut transport = Transport {
        bpm: 100.0,
        position: 0.0,
        playing: false,
        ..Default::default()
    };

    sync.sync_transport(&mut transport);
    assert!(transport.bpm > 100.0);

    sync.publish_local_tempo(136.0);
    assert!((sync.status_snapshot().bpm - 136.0).abs() < 0.01);

    sync.set_enabled(false);
    assert!(!sync.is_enabled());
}
