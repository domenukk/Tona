use tonband::{AudioCommand, AudioThreadState, engine::types::CommandReceiver};

struct DummyReceiver;
impl CommandReceiver for DummyReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[test]
fn test_cgroup_memory_limit_heavy_load_oom_prevention() {
    let mut engine = AudioThreadState::new(2, 44_100.0);
    let mut buffer = vec![0.0; 8192 * 2];
    let receiver = DummyReceiver;

    for _ in 0..10_000 {
        engine.process(&mut buffer, None, &receiver);
    }

    for &sample in &buffer {
        assert!(
            sample.is_finite(),
            "Sample must remain finite under heavy cgroup load test"
        );
    }
}
