use alloc::vec::Vec;

use audio_engine_macros::audio_node;

use crate::{
    events::TimedMidiEvent,
    graph::{AudioBufferPool, ProcessContext, SendConsumer},
};

#[doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/modules/external_midi_source.md"))]
#[audio_node]
#[node(
    name = "ExternalMidiSource",
    doc = "docs/modules/external_midi_source.md",
    source,
    manual_default
)]
#[outputs(out(Midi, required, doc = "MIDI Output"))]
#[derive(Debug)]
pub struct ExternalMidiSourceNode {
    /// Ring buffer consumer for incoming MIDI events.
    consumer: SendConsumer<TimedMidiEvent>,
    /// Scratch buffer to drain events without re-allocating.
    scratch: Vec<TimedMidiEvent>,
}

// SAFETY: consumer mutated only via &mut self in process(); no interior mutability exposed.
unsafe impl Sync for ExternalMidiSourceNode {}

impl ExternalMidiSourceNode {
    /// Create a new `ExternalMidiSourceNode` with the given ring buffer consumer.
    pub fn new(consumer: SendConsumer<TimedMidiEvent>) -> Self {
        Self {
            consumer,
            scratch: Vec::with_capacity(64),
        }
    }

    pub fn process(
        &mut self,
        _inputs: ExternalMidiSourceNodeInputs,
        outputs: &mut ExternalMidiSourceNodeOutputsWriter,
        _frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext<'_>,
    ) {
        self.scratch.clear();

        while let Ok(event) = self.consumer.0.pop() {
            crate::logging::debug!("ExternalMidiSourceNode popped event: {:?}", event.event);
            self.scratch.push(event);
        }

        let mut midi_buf = pool.get_midi_buffer();
        if !self.scratch.is_empty() {
            midi_buf.as_vec_mut().extend_from_slice(&self.scratch);
        }
        outputs.set_out(midi_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::{
        events::{MidiEvent, TimedMidiEvent},
        graph::{DataBatch, DataValue, GraphNode, SendConsumer},
    };

    #[test]
    fn test_external_midi_source_drains_events() {
        let (mut producer, consumer) = rtrb::RingBuffer::new(64);

        let note_on = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        };
        let note_off = TimedMidiEvent {
            timing: 32,
            event: MidiEvent::NoteOff {
                channel: 0,
                note: 60,
                velocity: 0.0,
            },
        };

        producer.push(note_on).unwrap();
        producer.push(note_off).unwrap();

        let mut node = ExternalMidiSourceNode::new(SendConsumer(consumer));
        let mut pool = AudioBufferPool::new();
        let inputs = DataBatch::new(Vec::default());
        let context = ProcessContext::default();

        let mut batch = node.process_buffer(inputs, 64, &mut pool, &context);

        let out_val = batch.pop().unwrap();
        if let DataValue::Midi(buf) = out_val {
            let events = buf.as_vec();
            assert_eq!(events.len(), 2);
            assert_eq!(events[0].event, note_on.event);
            assert_eq!(events[1].timing, 32);
        } else {
            panic!("Expected Midi output");
        }
    }

    #[test]
    fn test_external_midi_source_empty_produces_empty_buffer() {
        let (_producer, consumer) = rtrb::RingBuffer::new(64);

        let mut node = ExternalMidiSourceNode::new(SendConsumer(consumer));
        let mut pool = AudioBufferPool::new();
        let inputs = DataBatch::new(Vec::default());
        let context = ProcessContext::default();

        let mut batch = node.process_buffer(inputs, 64, &mut pool, &context);

        let out_val = batch.pop().unwrap();
        if let DataValue::Midi(buf) = out_val {
            assert_eq!(buf.as_vec().len(), 0);
        } else {
            panic!("Expected Midi output");
        }
    }

    #[test]
    fn test_external_midi_source_multiple_process_calls() {
        let (mut producer, consumer) = rtrb::RingBuffer::new(64);
        let mut node = ExternalMidiSourceNode::new(SendConsumer(consumer));
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        // First call: push 1 event
        producer
            .push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 48,
                    velocity: 1.0,
                },
            })
            .unwrap();

        let inputs = DataBatch::new(Vec::default());
        let mut batch = node.process_buffer(inputs, 64, &mut pool, &context);
        let out_val = batch.pop().unwrap();
        if let DataValue::Midi(buf) = out_val {
            assert_eq!(buf.as_vec().len(), 1);
        }

        // Second call: no events pushed → empty
        let inputs = DataBatch::new(Vec::default());
        let mut batch = node.process_buffer(inputs, 64, &mut pool, &context);
        let out_val = batch.pop().unwrap();
        if let DataValue::Midi(buf) = out_val {
            assert_eq!(buf.as_vec().len(), 0);
        }

        // Third call: push 3 events
        for note in [60, 64, 67] {
            producer
                .push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity: 0.5,
                    },
                })
                .unwrap();
        }

        let inputs = DataBatch::new(Vec::default());
        let mut batch = node.process_buffer(inputs, 64, &mut pool, &context);
        let out_val = batch.pop().unwrap();
        if let DataValue::Midi(buf) = out_val {
            assert_eq!(buf.as_vec().len(), 3);
        }
    }

    #[test]
    fn test_external_midi_source_is_generator() {
        let (_producer, consumer) = rtrb::RingBuffer::new(64);
        let node = ExternalMidiSourceNode::new(SendConsumer(consumer));
        assert!(
            node.is_generator(),
            "External MIDI source should be a generator node"
        );
    }

    #[test]
    fn test_external_midi_source_scratch_capacity() {
        let (_producer, consumer) = rtrb::RingBuffer::new(64);
        let node = ExternalMidiSourceNode::new(SendConsumer(consumer));
        assert!(
            node.scratch.capacity() >= 64,
            "Scratch buffer should be pre-allocated with capacity >= 64, got {}",
            node.scratch.capacity()
        );
    }
}
