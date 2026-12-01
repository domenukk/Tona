#![cfg(all(feature = "link", not(any(target_arch = "wasm32", target_os = "none"))))]

use tonband::{graph::Transport, link_sync::LinkTransportSync};

#[test]
fn test_link_transport_sync_bpm() {
    let mut link_sync = LinkTransportSync::new(120.0);
    link_sync.set_enabled(true);
    assert!(link_sync.is_enabled());

    let mut transport = Transport {
        bpm: 100.0,
        ..Default::default()
    };

    link_sync.sync_transport(&mut transport);

    // Transport BPM slews towards 120.0 or snaps.
    assert!(transport.bpm > 100.0 && transport.bpm <= 120.0);
}

#[test]
fn test_link_transport_sync_beat_alignment() {
    let mut link_sync = LinkTransportSync::new(120.0);
    link_sync.set_enabled(true);

    let mut transport = Transport {
        bpm: 120.0,
        position: 0.0,
        playing: true,
        ..Default::default()
    };

    link_sync.sync_transport(&mut transport);

    // If link is not playing by default, transport should sync its playing state to false.
    assert!(!transport.playing);
}
