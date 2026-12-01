use tonband::{graph::DataValue, modules::arranger_clock::ArrangerClockNode};

use crate::harness::TestHarness;

#[test]
fn test_arranger_clock_static() {
    let mut harness = TestHarness::new();
    let mut clock = ArrangerClockNode::new();

    // Set transport position manually
    harness.transport.position = 1.5; // Beat 1, Phase 0.5

    let outputs = harness.process(&mut clock, vec![], 100);

    assert_eq!(outputs.len(), 2);

    if let DataValue::Control(phase) = outputs[0] {
        assert_eq!(phase, 0.5);
    } else {
        panic!("Output 0 is not Control");
    }

    if let DataValue::Control(beat) = outputs[1] {
        assert_eq!(beat, 1.5);
    } else {
        panic!("Output 1 is not Control");
    }
}

#[test]
fn test_arranger_clock_running() {
    let mut harness = TestHarness::new();
    let mut clock = ArrangerClockNode::new();

    harness.set_playing(true);
    harness.transport.position = 0.0;
    harness.transport.bpm = 60.0; // 1 beat per second

    // Process 1 second of audio (44_100 frames at 44.1kHz)
    let frames = 44_100;
    let outputs = harness.process(&mut clock, vec![], frames);

    // At the end of the block, the position should be around 1.0 beat.
    // The output reflects the state BEFORE the update in harness.process.

    if let DataValue::Control(phase) = outputs[0] {
        assert_eq!(phase, 0.0);
    }

    if let DataValue::Control(beat) = outputs[1] {
        assert_eq!(beat, 0.0);
    }

    // Now process another block. Position should be updated by harness to 1.0.
    let outputs2 = harness.process(&mut clock, vec![], frames);

    // Now it should reflect the new position.
    if let DataValue::Control(phase) = outputs2[0] {
        assert!(phase < 0.01, "Phase should be wrap back to 0, got {phase}");
    }

    if let DataValue::Control(beat) = outputs2[1] {
        assert!((beat - 1.0).abs() < 0.01, "Beat should be ~1.0, got {beat}");
    }
}
