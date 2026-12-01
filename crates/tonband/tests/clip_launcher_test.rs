#![cfg(feature = "std")]

use std::time::Instant;

use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::clip_launcher::ClipLauncherNode,
};

#[test]
fn test_clip_launcher_triggering_and_quantization() {
    let mut launcher = ClipLauncherNode::new(4); // 4 tracks
    launcher.state.quantization = 4.0; // 1 bar quantization

    // Add a dummy clip to track 0, slot 0
    launcher.record_clip(0, 0);
    // This implicitly sets recording and playing index. Let's stop it.
    launcher.stop_track(0);

    // Now trigger it
    launcher.trigger_clip(0, 0);

    // It should be queued, not playing immediately
    assert_eq!(launcher.state.queued_clip_index[0], Some(0));
    assert_eq!(launcher.state.playing_clip_index[0], None);

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    // Push audio position across the boundary (0 -> 4.0)
    let frames = 128;
    let mut pos_buf = pool.get_audio_buffer(frames, 1);
    let pos_slice = pos_buf.as_raw_mut();
    for (i, item) in pos_slice.iter_mut().enumerate().take(frames) {
        *item = (i as f32 / frames as f32) * 5.0; // goes from 0.0 to 5.0
    }

    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::Audio(pos_buf));

    launcher.process_buffer(inputs, frames, &mut pool, &context);

    // Should now be playing since we crossed the 4.0 boundary
    assert_eq!(launcher.state.queued_clip_index[0], None);
    assert_eq!(launcher.state.playing_clip_index[0], Some(0));
}

#[test]
fn bench_clip_launcher_process() {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut launcher = ClipLauncherNode::new(16);

    // Fill with some clips
    for i in 0..16 {
        for j in 0..8 {
            launcher.record_clip(i, j);
        }
        launcher.trigger_clip(i, 0); // start them all
    }

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::default();

    // Warmup
    let mut inputs = DataBatch::new(vec![]);
    inputs.push(DataValue::Audio(pool.get_audio_buffer(128, 1)));
    launcher.process_buffer(inputs, 128, &mut pool, &context);

    let start = Instant::now();
    for i in 0..1000 {
        let mut in_batch = DataBatch::new(vec![]);
        let mut pos_buf = pool.get_audio_buffer(128, 1);
        let pos_slice = pos_buf.as_raw_mut();
        for (f, item) in pos_slice.iter_mut().enumerate().take(128) {
            *item = i as f32 + (f as f32 / 128.0);
        }
        in_batch.push(DataValue::Audio(pos_buf));
        launcher.process_buffer(in_batch, 128, &mut pool, &context);
    }
    let duration = start.elapsed();
    println!("ClipLauncher 1000x128 frames (16 tracks playing): {duration:?}");
}
