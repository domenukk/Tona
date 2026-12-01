use tonarack::audio::graph::AudioBufferPool;

#[test]
fn test_leak_pooled_buffer() {
    let mut pool = AudioBufferPool::new();
    let buf = pool.get_audio_buffer(128, 2);
    assert_eq!(buf.frames(), 128);
    assert_eq!(buf.channels(), 2);
    drop(buf);

    // Dropping an unreturned PooledAudioBuffer must not poison or panic the pool on reuse.
    let next = pool.get_audio_buffer(128, 2);
    assert_eq!(next.frames(), 128);
    assert_eq!(next.channels(), 2);
    pool.return_audio_buffer(next);
}
