#![cfg(feature = "std")]

use std::sync::Arc;

use tonband::graph::transport::Transport;

#[test]
fn test_transport_time_signature() {
    let mut transport = Transport::default();

    // Default should be 4/4
    assert_eq!(transport.get_time_signature(0.0), (4, 4));
    assert_eq!(transport.get_time_signature(10.0), (4, 4));

    // Add markers
    transport.time_sig_map = Arc::new(vec![(0.0, 4, 4), (4.0, 3, 4), (10.0, 5, 4)]);

    assert_eq!(transport.get_time_signature(0.0), (4, 4));
    assert_eq!(transport.get_time_signature(3.9), (4, 4));
    assert_eq!(transport.get_time_signature(4.0), (3, 4));
    assert_eq!(transport.get_time_signature(5.0), (3, 4));
    assert_eq!(transport.get_time_signature(9.9), (3, 4));
    assert_eq!(transport.get_time_signature(10.0), (5, 4));
    assert_eq!(transport.get_time_signature(20.0), (5, 4));
}

#[test]
fn test_transport_time_signature_large_map() {
    let mut transport = Transport::default();
    let entries: Vec<(f64, u16, u16)> = (0..16u16)
        .map(|i| (f64::from(i) * 4.0, (i % 5) + 3, 4))
        .collect();
    transport.time_sig_map = Arc::new(entries);
    for i in 0..16u16 {
        let beat = f64::from(i) * 4.0;
        assert_eq!(transport.get_time_signature(beat), ((i % 5) + 3, 4));
        assert_eq!(transport.get_time_signature(beat + 2.5), ((i % 5) + 3, 4));
    }
}
