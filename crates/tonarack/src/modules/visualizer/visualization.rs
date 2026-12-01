use std::sync::Mutex;

use audio_engine::graph::GraphNode;
use bevy::prelude::*;
use rtrb::{Consumer, Producer, RingBuffer};

use crate::audio::graph::PendingProcessor;

/// Component for the consumer side of an audio visualization stream.
#[derive(Component)]
pub struct AudioVisualizationStream {
    /// The consumer end of the ring buffer, protected by a mutex.
    pub consumer: Mutex<Consumer<f32>>,
}

impl std::fmt::Debug for AudioVisualizationStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioVisualizationStream")
            .field("consumer", &"<Consumer>")
            .finish()
    }
}

/// Helper to read available data from the stream into a buffer.
pub fn read_stream_to_buffer(stream: &AudioVisualizationStream, buffer: &mut Vec<f32>) {
    let mut consumer = match stream.consumer.try_lock() {
        Ok(guard) => guard,
        Err(err) => {
            debug!("Skipping contended audio visualization stream read: {err}");
            return;
        }
    };
    while !consumer.is_empty() {
        let slots = consumer.slots();
        if slots == 0 {
            break;
        }
        match consumer.read_chunk(slots) {
            Ok(chunk) => {
                let (a, b) = chunk.as_slices();
                buffer.extend_from_slice(a);
                buffer.extend_from_slice(b);
                chunk.commit_all();
            }
            Err(err) => {
                debug!("Audio visualization chunk read paused: {err}");
                break;
            }
        }
    }
}

/// Helper to prepare a node for visualization.
/// Spawns the node with a producer and attaches the consumer to the entity.
pub fn prepare_visualization_node<N, F>(
    commands: &mut Commands,
    entity: Entity,
    create_node: F,
    ring_buffer_size: usize,
) where
    N: GraphNode + 'static,
    F: FnOnce(Option<Producer<f32>>) -> N,
{
    let (producer, consumer) = RingBuffer::new(ring_buffer_size);
    let node = create_node(Some(producer));

    commands.entity(entity).insert((
        AudioVisualizationStream {
            consumer: Mutex::new(consumer),
        },
        PendingProcessor(Box::new(node)),
    ));
}
