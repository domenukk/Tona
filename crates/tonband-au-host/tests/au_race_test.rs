use std::{
    sync::{Arc, Mutex, TryLockError},
    thread,
};

struct AuInputDataMock {
    buffer: Vec<f32>,
    channels: usize,
}

#[test]
fn test_au_host_concurrent_render_race_prevention() {
    let input_data = Arc::new(Mutex::new(AuInputDataMock {
        buffer: vec![0.0; 8192],
        channels: 2,
    }));

    let input_data_render = input_data.clone();
    let input_data_ipc = input_data;

    let handle_render = thread::spawn(move || {
        for _ in 0..10_000 {
            match input_data_render.try_lock() {
                Ok(data) => {
                    let sum: f32 = data.buffer.iter().sum();
                    assert!(sum.is_finite());
                }
                Err(TryLockError::WouldBlock) => {
                    // Contention is expected in concurrent test
                }
                Err(TryLockError::Poisoned(e)) => {
                    panic!("Lock poisoned: {e}");
                }
            }
            thread::yield_now();
        }
    });

    let handle_ipc = thread::spawn(move || {
        for i in 0..10_000 {
            let mut data = input_data_ipc.lock().expect("mutex lock poisoned");
            data.channels = 2;
            data.buffer[0] = i as f32;
            drop(data);
            thread::yield_now();
        }
    });

    handle_render.join().unwrap();
    handle_ipc.join().unwrap();
}
