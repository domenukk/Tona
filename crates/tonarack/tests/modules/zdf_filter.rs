use audio_engine::{
    buffer_pool::AudioBufferPool,
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{ZdfFilterNode, zdf_filter::ZdfFilterType},
};
use bevy::prelude::*;
use tonarack::{core::module::TonaRackModule, modules::zdf_filter::ZdfFilterModule};

#[test]
fn test_zdf_filter_audio_topologies() {
    let mut pool = AudioBufferPool::new();
    let frames = 256;
    let ctx = ProcessContext::new(48000.0, 2, 0);

    for filter_type in [
        ZdfFilterType::SvfLowpass,
        ZdfFilterType::SvfMorph,
        ZdfFilterType::Ladder24dB,
        ZdfFilterType::Korg35,
        ZdfFilterType::DiodeLadder,
    ] {
        let mut filter = ZdfFilterNode::new(filter_type);
        filter.set_parameter("cutoff", DataValue::Control(800.0));
        filter.set_parameter("resonance", DataValue::Control(0.65));
        filter.set_parameter("drive", DataValue::Control(6.0));
        filter.set_parameter("morph", DataValue::Control(0.5));
        filter.set_parameter("oversample", DataValue::Control(2.0));

        let mut input = pool.get_audio_buffer(frames, 2);
        for i in 0..frames {
            let val = if (i / 12) % 2 == 0 { 0.8 } else { -0.8 };
            assert!(input.set(i, 0, val).is_ok());
            assert!(input.set(i, 1, val).is_ok());
        }

        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(input));
        let mut out = filter.process_buffer(batch, frames, &mut pool, &ctx);
        let out_buf = out.take_audio(0, &mut pool).expect("expected audio output");
        let energy: f32 = out_buf.as_raw().iter().map(|s| s * s).sum();
        assert!(energy > 0.01 && energy.is_finite());
        pool.return_audio_buffer(out_buf);
    }
}

#[test]
fn test_zdf_filter_module_trait_and_ui() {
    let module = ZdfFilterModule;
    assert_eq!(module.name(), "Zdf Filter");
    assert_eq!(module.category(), "Filter");

    let mut state = module.default_state();
    state.set_parameter("cutoff", DataValue::Control(1500.0));
    assert_eq!(
        state.get_parameter("cutoff"),
        Some(DataValue::Control(1500.0))
    );

    let node = module.spawn_audio_node();
    assert_eq!(node.definition().name, "Zero-Delay Feedback Filter");
    assert_eq!(node.definition().inputs.len(), 9);

    let mut world = World::new();
    let parent = world.spawn_empty().id();
    module.build_ui(&mut world.commands(), parent);
    world.flush();
}
