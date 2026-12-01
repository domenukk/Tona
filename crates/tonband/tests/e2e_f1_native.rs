use tonband::{AudioCommand, AudioThreadState, engine::types::CommandReceiver};

struct DummyReceiver;
impl CommandReceiver for DummyReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[test]
fn test_native_startup_and_processing() {
    let mut engine = AudioThreadState::new(2, 44_100.0);

    // Simulate real-time blocks
    let mut buffer = vec![0.0; 256 * 2];
    let receiver = DummyReceiver;
    for _ in 0..10 {
        // process 10 blocks
        engine.process(&mut buffer, None, &receiver);
    }

    // Verify output buffer contains finite values after processing
    for (i, &sample) in buffer.iter().enumerate() {
        assert!(
            sample.is_finite(),
            "Output sample at index {i} is non-finite: {sample}"
        );
    }
}
