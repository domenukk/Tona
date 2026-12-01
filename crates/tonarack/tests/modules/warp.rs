use std::sync::Arc;

use audio_engine::{
    buffer_pool::AudioBufferPool,
    data_model::arranger::WarpMarker,
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::warp::{WarpAlgorithmMode, WarpNode},
};
use bevy::prelude::*;
use tonarack::{core::module::TonaRackModule, modules::warp::WarpModule};

#[test]
fn test_warp_module_modes() {
    let mut pool = AudioBufferPool::new();
    let frames = 256;
    let ctx = ProcessContext::new(48000.0, 2, 0);

    let mut sample = vec![0.0f32; 4800 * 2];
    for i in 0..4800 {
        let s = (2.0 * core::f32::consts::PI * 220.0 * (i as f32) / 48000.0).sin() * 0.5;
        sample[i * 2] = s;
        sample[i * 2 + 1] = s;
    }

    for mode in [
        WarpAlgorithmMode::Beats,
        WarpAlgorithmMode::Tones,
        WarpAlgorithmMode::Texture,
        WarpAlgorithmMode::Complex,
    ] {
        let mut node = WarpNode::default();
        node.sample_data = Some(Arc::new(sample.clone()));
        node.channels = 2;
        node.sample_rate = 48000.0;
        node.warp_markers = vec![
            WarpMarker {
                beat_offset: 0.0,
                sample_offset: 0,
            },
            WarpMarker {
                beat_offset: 1.0,
                sample_offset: 4800,
            },
        ];
        node.warp_mode = mode as u8 as f32;

        let mut pos_buf = pool.get_audio_buffer(frames, 1);
        for f in 0..frames {
            assert!(
                pos_buf
                    .set(f, 0, (f as f32) / (frames as f32) * 0.5)
                    .is_ok()
            );
        }

        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(pos_buf));
        let mut out = node.process_buffer(batch, frames, &mut pool, &ctx);
        let out_buf = out.take_audio(0, &mut pool).expect("expected audio output");
        for &s in out_buf.as_raw() {
            assert!(s.is_finite());
        }
        pool.return_audio_buffer(out_buf);
    }
}

#[test]
fn test_warp_module_trait_and_ui() {
    let module = WarpModule;
    assert_eq!(module.name(), "Warp");
    assert_eq!(module.category(), "Instruments");

    let mut state = module.default_state();
    state.set_parameter("warp_mode", DataValue::Control(2.0));
    assert_eq!(
        state.get_parameter("warp_mode"),
        Some(DataValue::Control(2.0))
    );

    let node = module.spawn_audio_node();
    assert_eq!(node.definition().name, "Warp");

    let mut world = World::new();
    let parent = world.spawn_empty().id();
    module.build_ui(&mut world.commands(), parent);
    world.flush();
}
