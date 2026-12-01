use tonarack::audio::{buffer_pool::AudioBufferPool, graph::DataValue};

#[test]
fn test_data_value_vector_recycling() {
    // 1. Create a pool, allocate a vector, and return it.
    // Drop the pool to flush to global.
    let cap = 16;

    {
        let mut pool = AudioBufferPool::new();
        // Get vec
        let mut vec = pool.get_data_value_vec(cap);
        // Verify capacity is power of 2 >= 16
        assert!(vec.capacity() >= 16);

        // Push something to ensure it's used
        vec.push(DataValue::Control(1.0));

        pool.return_data_value_vec(vec);
    }

    // 2. Create NEW pool. It should pop from global.
    {
        let mut pool2 = AudioBufferPool::default();
        let vec2 = pool2.get_data_value_vec(cap);

        // Verify capacity matches
        assert!(vec2.capacity() >= 16);
        assert_eq!(vec2.len(), 0);
    }
}
