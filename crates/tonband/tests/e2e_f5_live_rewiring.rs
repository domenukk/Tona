use crossbeam_queue::ArrayQueue;
use tonband::{
    AudioCommand, AudioThreadState, engine::types::CommandReceiver, graph::NodeId,
    modules::amplifier::AmplifierNode,
};

struct MyReceiver {
    queue: ArrayQueue<AudioCommand>,
}

impl CommandReceiver for MyReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        self.queue.pop()
    }
}

#[test]
fn test_live_graph_rewiring() {
    let mut engine = AudioThreadState::new(2, 44_100.0);

    let receiver = MyReceiver {
        queue: ArrayQueue::new(10),
    };

    let node_id = NodeId::new();
    let amp_node = Box::new(AmplifierNode::default());
    if let Err(e) = receiver
        .queue
        .push(AudioCommand::SpawnNode(node_id, amp_node))
    {
        panic!("Failed to push: {e:?}");
    }

    let mut buffer = vec![0.0; 256 * 2];
    engine.process(&mut buffer, None, &receiver);

    if let Err(e) = receiver.queue.push(AudioCommand::DespawnNode(node_id)) {
        panic!("Failed: {e:?}");
    }
    engine.process(&mut buffer, None, &receiver);

    assert_eq!(buffer.len(), 256 * 2);
}
