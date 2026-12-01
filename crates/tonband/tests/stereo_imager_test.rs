#![cfg(test)]
use tonband::{
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::stereo_imager::StereoImagerNode,
};

#[test]
fn test_stereo_imager_buffer_mismatch() {
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(44_100.0, 2, 0);

    let mut imager = StereoImagerNode::default();

    // Create a buffer with FEWER frames than requested
    let small_frames = 32;
    let requested_frames = 64;

    let buf = pool.get_audio_buffer(small_frames, 2);

    let mut inputs = DataBatch::new(Vec::default());
    inputs.push(DataValue::Audio(buf));

    // This should NOT panic now
    let mut out = imager.process_buffer(inputs, requested_frames, &mut pool, &context);

    let out_audio = out.remove(0).into_audio().unwrap();
    assert_eq!(out_audio.frames(), requested_frames);

    pool.return_audio_buffer(out_audio);
}
