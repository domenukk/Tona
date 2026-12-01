#![cfg(test)]
use tonband::{graph::Transport, link_sync::LinkTransportSync};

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

    // When disabled, sync shouldn't change the transport
    sync.sync_transport(&mut transport);

    assert_eq!(transport.bpm, 100.0);
    assert_eq!(transport.position, 0.0);
    assert!(!transport.playing);
}

#[cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]
#[test]
fn test_link_sync_enabled_behavior() {
    let mut sync = LinkTransportSync::new(120.0);
    sync.set_enabled(true);
    assert!(sync.is_enabled());

    let mut transport = Transport {
        bpm: 100.0,
        position: 0.0,
        playing: false,
        ..Default::default()
    };

    // Simulate one sync loop. In rusty_link, the session state
    // captures the link BPM (default 120.0 unless changed).
    sync.sync_transport(&mut transport);

    // BPM should slew towards 120
    assert!(transport.bpm > 100.0);
}
