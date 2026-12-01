use tonarack::audio::graph::AudioBuffer;

#[test]
fn test_audio_buffer_silence() {
    let buf = AudioBuffer::empty();
    assert!(buf.is_silent());
    assert_eq!(buf.frames(), 0);

    let data = vec![0.0; 100];
    let mut buf = audio_engine::graph::AudioBufferPool::audio_from(data, 2);
    // Wrap doesn't verify content, assumes non-silent
    assert!(!buf.is_silent());

    buf.make_silent();
    assert!(buf.is_silent());
    assert_eq!(buf.as_raw()[0], 0.0);

    buf.fill(0.5);
    assert!(!buf.is_silent());

    buf.fill(0.0);
    assert!(buf.is_silent());

    buf.as_raw_mut()[0] = 0.1;
    // accessing mutably unsets silent provided the wrapper tracks it,
    // which we implemented in as_raw_mut
    assert!(!buf.is_silent());
}

#[test]
fn test_audio_buffer_mixing() {
    let mut dest = audio_engine::graph::AudioBufferPool::audio_from(vec![0.0; 4], 2);
    dest.fill(0.1);

    let mut src = audio_engine::graph::AudioBufferPool::audio_from(vec![0.2; 4], 2);

    // Mix src into dest with gain 0.5
    dest.mix_from(&src, 0.5).unwrap();

    // 0.1 + 0.2 * 0.5 = 0.2
    for &sample in dest.as_raw() {
        assert!((sample - 0.2).abs() < 1e-6);
    }

    // Test mixing silent buffer
    src.make_silent();
    dest.fill(0.5);
    dest.mix_from(&src, 1.0).unwrap();
    // Should be unchanged
    for &sample in dest.as_raw() {
        assert!((sample - 0.5).abs() < 1e-6);
    }
}

#[test]
fn test_planar_conversion() {
    // 2 frames, 2 channels
    // Interleaved: L0, R0, L1, R1
    let data = vec![1.0, 2.0, 3.0, 4.0];
    let buf = audio_engine::graph::AudioBufferPool::audio_from(data, 2);

    let mut planar = Vec::new();
    for c in 0..2 {
        let mut channel_data = Vec::new();
        for f in 0..2 {
            channel_data.push(buf.get(f, c).unwrap());
        }
        planar.push(channel_data);
    }
    assert_eq!(planar.len(), 2); // 2 channels
    assert_eq!(planar[0].len(), 2); // 2 frames

    // Channel 0 (Left): 1.0, 3.0
    assert_eq!(planar[0], vec![1.0, 3.0]);
    // Channel 1 (Right): 2.0, 4.0
    assert_eq!(planar[1], vec![2.0, 4.0]);

    // Round trip
    let pool_buf = audio_engine::graph::AudioBufferPool::create_from_planar(&planar);
    let buf2 = AudioBuffer::from_pooled(pool_buf, 2);
    assert_eq!(buf2.as_raw(), buf.as_raw());
    assert_eq!(buf2.channels(), 2);
}

#[test]
fn test_apply_gain() {
    let mut buf = audio_engine::graph::AudioBufferPool::audio_from(vec![1.0; 4], 2);
    buf.apply_gain(0.5);
    buf.bake_gain();
    for &sample in buf.as_raw() {
        assert!((sample - 0.5).abs() < 1e-6);
    }

    buf.apply_gain(0.0);
    assert!(buf.is_silent());
    for &sample in buf.as_raw() {
        assert_eq!(sample, 0.0);
    }
}
