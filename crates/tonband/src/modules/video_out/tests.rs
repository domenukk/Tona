use rtrb::RingBuffer;

use super::*;
use crate::graph::{DataValue, GraphNode, Transport};

#[test]
fn test_video_out_dropped_frames_increments_on_full_ringbuffer() {
    let mut pool = AudioBufferPool::new();
    pool.ensure_warm(8);

    let (prod, mut cons) = RingBuffer::<VisualFrameUniforms>::new(2);
    let mut node = VideoOutNode::new(Some(prod));
    assert_eq!(node.dropped_frames(), 0);

    let frames = 800usize; // 1 frame @ 48 kHz / 60 FPS
    let transport = Transport {
        bpm: 120.0,
        playing: true,
        ..Transport::default()
    };
    let ctx = ProcessContext {
        sample_rate: 48_000.0,
        channels: 2,
        transport: &transport,
        delta_time: frames as f32 / 48_000.0,
        ..ProcessContext::default()
    };

    for _ in 0..5 {
        let mut inputs = pool.get_data_batch(10);
        inputs.push(DataValue::Audio(pool.get_audio_buffer_zeroed(frames, 2)));
        for _ in 0..MAX_VISUAL_STEMS {
            inputs.push(DataValue::None);
        }
        inputs.push(DataValue::Control(60.0));
        let out = node.process_buffer(inputs, frames, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
    }

    assert_eq!(node.emitted_frames(), 5);
    assert_eq!(node.dropped_frames(), 3);
    assert!(cons.pop().is_ok());
    assert!(cons.pop().is_ok());
    assert!(cons.pop().is_err());

    node.reset_impl();
    assert_eq!(node.dropped_frames(), 0);
}
