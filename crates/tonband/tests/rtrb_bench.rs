use rtrb::RingBuffer;

#[test]
fn test_rtrb() {
    let (mut p, mut c) = RingBuffer::<f32>::new(1024);
    let data = vec![0.5f32; 128];
    // NOLINT: a failed reservation is caught by the following `assert_eq!(c.slots(), 128)`.
    if let Ok(mut chunk) = p.write_chunk(data.len()) {
        let (s1, s2) = chunk.as_mut_slices();
        let l1 = s1.len();
        s1.copy_from_slice(&data[..l1]);
        s2.copy_from_slice(&data[l1..]);
        chunk.commit_all();
    }

    // Verify the data was written and can be read back correctly
    assert_eq!(c.slots(), 128, "Should have 128 slots available to read");

    // NOLINT: the Err branch is handled by the `else { panic!(...) }` below.
    if let Ok(chunk) = c.read_chunk(128) {
        let (s1, s2) = chunk.as_slices();
        let mut read_data = Vec::with_capacity(128);
        read_data.extend_from_slice(s1);
        read_data.extend_from_slice(s2);
        chunk.commit_all();

        assert_eq!(read_data.len(), 128, "Should read 128 samples");
        for (i, &val) in read_data.iter().enumerate() {
            assert_eq!(val, 0.5, "Sample {i} should be 0.5, got {val}");
        }
    } else {
        panic!("Failed to read from ring buffer");
    }
}
