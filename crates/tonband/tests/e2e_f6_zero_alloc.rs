use tonband::{AudioCommand, AudioThreadState, engine::types::CommandReceiver};

struct DummyReceiver;
impl CommandReceiver for DummyReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[test]
fn test_hot_path_zero_alloc() {
    let mut engine = AudioThreadState::new(2, 44_100.0);

    // warm up
    let mut buffer = vec![0.0; 256 * 2];
    let receiver = DummyReceiver;

    for _ in 0..10 {
        engine.process(&mut buffer, None, &receiver);
    }

    // Verify warm-up produced finite output
    for &sample in &buffer {
        assert!(sample.is_finite(), "Warm-up produced non-finite sample");
    }

    #[cfg(feature = "std")]
    {
        // the guard — will panic if any allocation occurs
        let rt_guard = tonband::safety::RealTimeGuard::new();
        for _ in 0..100_000 {
            engine.process(&mut buffer, None, &receiver);
        }
        drop(rt_guard);

        // Verify zero-alloc processing produced finite output
        for &sample in &buffer {
            assert!(
                sample.is_finite(),
                "Zero-alloc processing produced non-finite sample"
            );
        }
    }
    #[cfg(not(feature = "std"))]
    {
        // process anyway
        for _ in 0..100_000 {
            engine.process(&mut buffer, None, &receiver);
        }
        for &sample in &buffer {
            assert!(
                sample.is_finite(),
                "No-std processing produced non-finite sample"
            );
        }
    }
}
