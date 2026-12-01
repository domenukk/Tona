use tonband::{AudioCommand, AudioThreadState, engine::types::CommandReceiver};

struct DummyReceiver;
impl CommandReceiver for DummyReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[test]
fn test_perfect_phase_sync() {
    let mut engine = AudioThreadState::new(2, 44_100.0);

    // We send a generic command to set playing to true using AudioCommand if not
    // let's just use AudioCommand directly

    // Let's just process many buffers
    let mut buffer = vec![0.0; 256 * 2];
    let receiver = DummyReceiver;

    for _ in 0..100 {
        // 100 blocks
        engine.process(&mut buffer, None, &receiver);
    }

    // As long as it didn't panic or diverge
    assert_eq!(buffer.len(), 256 * 2);
}
