#![cfg(feature = "std")]

use tonband::modules::chordifier::ChordifierNode;

#[test]
fn test_chordifier_zero_alloc_on_chords() {
    let mut chordifier = ChordifierNode::default();

    // Perform processing under RealTimeGuard to ensure zero heap allocations
    let rt_guard = tonband::safety::RealTimeGuard::new();

    // Simulate active chord processing
    for note in 0..128u8 {
        chordifier.active_chords[note as usize].clear();
        chordifier.active_chords[note as usize].extend_from_slice(&[note, note + 4, note + 7]);
    }

    chordifier.pending_events.clear();

    drop(rt_guard);
}
