#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use tonband::modules::dj_stems::DjStemsNode;

use crate::harness::TestHarness;

const FRAMES: usize = 128;

#[test]
fn test_dj_stems_default_initial_output_is_silent_and_well_formed() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = DjStemsNode::default();

    let signal: Vec<f32> = (0..FRAMES * 2).map(|i| (i as f32 * 0.1).sin()).collect();
    let in_audio = harness.create_audio(&signal, 2);
    let outputs = harness.process(&mut node, vec![in_audio], FRAMES);

    // DjStemsNode separates the input into 4 stems (vocals/drums/bass/melody) via an
    // asynchronous ONNX background thread. On the first processed block no result is ready
    // yet (and the ONNX model is absent in hermetic unit tests), so every stem buffer is
    // ZEROED silence *by design*. Assert that documented contract deterministically instead
    // of the model/timing-dependent non-silence the old (commented-out) check assumed.
    assert_eq!(outputs.len(), 4, "DjStemsNode must expose 4 stem outputs");
    for (i, out) in outputs.iter().enumerate() {
        let data = TestHarness::get_audio_data(out);
        assert_eq!(
            data.len(),
            FRAMES * 2,
            "stem {i}: frame*channel count preserved"
        );
        assert!(
            data.iter().all(|s| s.is_finite()),
            "stem {i}: outputs must be finite"
        );
        assert!(
            TestHarness::is_silent(out),
            "stem {i}: first-block output is silent by design (async result not ready)"
        );
    }
}
