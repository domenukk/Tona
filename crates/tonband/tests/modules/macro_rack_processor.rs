use std::{vec, vec::Vec};

use tonband::{
    graph::{DataValue, GraphNode},
    modules::macro_rack::{MacroRackProcessor, ParallelChainMode},
};

use crate::harness::TestHarness;

const TEST_FRAMES: usize = 256;
const TEST_SAMPLE_RATE: f32 = 48_000.0;

#[test]
fn test_macro_rack_processor_modes_and_parameters() {
    let mut harness = TestHarness::new()
        .with_channels(2)
        .with_sample_rate(TEST_SAMPLE_RATE);

    let stereo_in: Vec<f32> = (0..TEST_FRAMES * 2)
        .map(|i| {
            let frame = i / 2;
            let ch = i % 2;
            let phase = core::f32::consts::TAU * 440.0 * (frame as f32) / TEST_SAMPLE_RATE;
            if ch == 0 {
                phase.sin() * 0.5
            } else {
                phase.cos() * 0.5
            }
        })
        .collect();

    for mode in [
        ParallelChainMode::ParallelSum,
        ParallelChainMode::MidSideSplit,
        ParallelChainMode::Multiband3WaySplit,
        ParallelChainMode::ChainSelectorMorph,
    ] {
        let mut node = MacroRackProcessor::new(TEST_SAMPLE_RATE, mode);
        node.activate(f64::from(TEST_SAMPLE_RATE), TEST_FRAMES);
        node.set_parameter("low_crossover", DataValue::Control(150.0));
        node.set_parameter("high_crossover", DataValue::Control(2800.0));
        node.set_parameter("chain_selector", DataValue::Control(0.4));
        node.set_parameter("macro_1", DataValue::Control(0.75));

        assert_eq!(
            node.get_parameter("low_crossover"),
            Some(DataValue::Control(150.0))
        );
        assert_eq!(
            node.get_parameter("high_crossover"),
            Some(DataValue::Control(2800.0))
        );
        assert_eq!(
            node.get_parameter("chain_selector"),
            Some(DataValue::Control(0.4))
        );
        assert_eq!(
            node.get_parameter("macro_1"),
            Some(DataValue::Control(0.75))
        );

        let out = harness.process(
            &mut node,
            vec![harness.create_audio(&stereo_in, 2)],
            TEST_FRAMES,
        );
        let max_amp = TestHarness::max_amplitude(&out[0]);
        assert!(
            max_amp > 0.1 && max_amp.is_finite(),
            "Mode {mode:?} must produce finite non-silent audio (got {max_amp})"
        );

        GraphNode::reset(&mut node);
    }
}
