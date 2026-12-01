#![cfg(target_arch = "wasm32")]
use tonband::{AudioCommand, AudioThreadState, engine::types::CommandReceiver};
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

struct DummyReceiver;
impl CommandReceiver for DummyReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[wasm_bindgen_test]
fn test_wasm_startup_and_processing() {
    let mut engine = AudioThreadState::new(2, 44_100.0);

    // Simulate real-time blocks
    let mut buffer = vec![0.0; 256 * 2];
    let receiver = DummyReceiver;
    for _ in 0..10 {
        // process 10 blocks
        engine.process(&mut buffer, None, &receiver);
    }

    let mut non_zero = false;
    for &sample in &buffer {
        if sample != 0.0 {
            non_zero = true;
            break;
        }
    }
    // We didn't send any nodes, so output is zero
    assert!(!non_zero);
}
