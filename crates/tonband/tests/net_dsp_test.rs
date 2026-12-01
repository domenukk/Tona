#![cfg(all(feature = "std", feature = "all_modules"))]

use std::{
    net::UdpSocket,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use tonband::{
    buffer_pool,
    commands::AudioCommand,
    engine::AudioThreadState,
    graph::{
        AudioBufferPool, DataBatch, DataType, GraphNode, NodeDefinition, NodeId, PortDefinition,
        ProcessContext,
    },
    modules::NetworkDspNode,
};

#[derive(Debug, Default)]
pub struct InputCopyNode;

impl GraphNode for InputCopyNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn is_generator(&self) -> bool {
        true
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "InputCopyNode".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                false.into(),
                "",
            )],
        }
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let mut output = DataBatch::with_capacity_and_pool(1, pool);
        if let Some(in_buf) = ctx.hardware_input {
            let mut out_buf = pool.get_audio_buffer(frames, in_buf.channels());
            out_buf.as_raw_mut().copy_from_slice(in_buf.as_raw());
            output.push_with_pool(tonband::graph::DataValue::Audio(out_buf), pool);
        } else {
            output.push_with_pool(tonband::graph::DataValue::None, pool);
        }
        inputs.return_to_pool(pool);
        output
    }
}

#[test]
fn test_net_dsp_basic() {
    // Input is 0.2, server adds 0.2 -> expected output is 0.4
    const EXPECTED: f32 = 0.4;

    // Clear buffer pool to prevent contamination from earlier tests.
    buffer_pool::clear_global_pool();

    // 1. Setup mock server
    let server_socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let server_addr = server_socket.local_addr().unwrap();
    let running = Arc::new(AtomicBool::new(true));
    let running_clone = running.clone();

    let server_thread = thread::spawn(move || {
        let mut buf = vec![0u8; 65_535];
        server_socket
            .set_read_timeout(Some(std::time::Duration::from_millis(50)))
            .expect("set_read_timeout");
        while running_clone.load(Ordering::Relaxed) {
            match server_socket.recv_from(&mut buf) {
                Ok((len, src)) => {
                    let processed = bytemuck::cast_slice::<u8, f32>(&buf[..len]);
                    let mut modified = processed.to_vec();
                    for x in &mut modified {
                        *x += 0.2; // Modify data
                    }
                    let byte_data = bytemuck::cast_slice::<f32, u8>(&modified);
                    let bytes_sent = server_socket.send_to(byte_data, src).expect("send_to");
                    assert_eq!(bytes_sent, byte_data.len());
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(_e) => break,
            }
        }
    });

    // 2. Setup engine and nodes
    let mut engine = AudioThreadState::new(2, 44_100.0);
    let (tx, rx) = crossbeam_channel::unbounded();

    let input_node_id = NodeId::new();
    let net_node_id = NodeId::new();

    let net_node = NetworkDspNode::new(server_addr.to_string());
    let input_def = InputCopyNode.definition();
    let net_def = net_node.definition();

    tx.send(AudioCommand::SpawnNode(
        input_node_id,
        Box::new(InputCopyNode),
    ))
    .unwrap();
    tx.send(AudioCommand::SpawnNode(net_node_id, Box::new(net_node)))
        .unwrap();

    tx.send(AudioCommand::SetMasterOutput(Some(net_node_id)))
        .unwrap();

    let wires = vec![tonband::commands::RenderWire {
        source: input_node_id,
        source_port: 0,
        target: net_node_id,
        target_port: 0,
        feedback: false,
    }];

    tx.send(AudioCommand::UpdateTopology {
        modulations: vec![],
        wires,
        execution_order: vec![
            vec![tonband::graph::ExecutionUnit::Node(input_node_id)],
            vec![tonband::graph::ExecutionUnit::Node(net_node_id)],
        ],
        definitions: vec![(input_node_id, input_def), (net_node_id, net_def)],
    })
    .unwrap();

    engine.process_incoming_commands(&rx);

    // Retry: non-blocking socket may need multiple attempts before server responds.
    let mut output = vec![0.0; 256];
    let input = vec![0.2; 256]; // 128 frames stereo

    // Retry with 5-second timeout to handle scheduling delays under load.
    let start = std::time::Instant::now();
    let mut success = false;
    while start.elapsed() < std::time::Duration::from_secs(5) {
        output.fill(0.0);
        engine.process(&mut output, Some(&input), &rx);

        for &sample in &output {
            if (sample - EXPECTED).abs() < 1e-4 {
                success = true;
                break;
            }
        }
        if success {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(5));
    }

    // Stop server
    running.store(false, Ordering::Relaxed);
    server_thread.join().unwrap();

    assert!(
        success,
        "Output did not match expected processed data (approx {EXPECTED}). Output: {:?}",
        &output[..10]
    );
}
