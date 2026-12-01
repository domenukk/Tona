use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferPool, ProcessContext, SendConsumer};

/// `TrackBusNode` struct.
#[derive(Debug)]
#[audio_node]
#[node(name = "TrackBus", doc = "docs/modules/track_bus.md")]
#[outputs(out(Audio, required, doc = "Internal Track Bus Input (Resampled)"))]
pub struct TrackBusNode {
    /// The `consumer`.
    pub consumer: Option<SendConsumer<f32>>,
}

// SAFETY: consumer mutated only via &mut self in process(); no interior mutability exposed.
unsafe impl Sync for TrackBusNode {}

impl TrackBusNode {
    /// `new(consumer` function.
    #[must_use]
    pub const fn new(consumer: Option<SendConsumer<f32>>) -> Self {
        Self { consumer }
    }
}

impl Default for TrackBusNode {
    fn default() -> Self {
        Self::new(None)
    }
}

impl TrackBusNode {
    pub(crate) fn process(
        &mut self,
        _inputs: TrackBusNodeInputs,
        outputs: &mut TrackBusNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let channels = context.channels.max(1);
        let mut out_buf = pool.get_audio_buffer(frames, channels);
        out_buf.fill(0.0);

        if let Some(consumer) = self.consumer.as_mut() {
            let samples_needed = frames * channels;
            let raw = out_buf.as_raw_mut();

            let mut read = 0;
            while read < samples_needed {
                // NOLINT: an empty ring buffer (Err) is handled by the `else { break }` below; remaining output samples stay silent (buffer was zero-filled).
                if let Ok(val) = consumer.0.pop() {
                    raw[read] = val;
                    read += 1;
                } else {
                    break;
                }
            }
        }

        outputs.set_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DataBatch, GraphNode};

    #[test]
    fn test_track_bus_default_has_no_consumer() {
        let node = TrackBusNode::default();
        assert!(node.consumer.is_none());
    }

    #[test]
    fn test_track_bus_silent_output_without_consumer() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = TrackBusNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 2, 0);
        let frames = 64;

        let batch = DataBatch::default();
        let outputs = node.process_buffer(batch, frames, &mut pool, &context);
        let out = outputs[0].as_audio().expect("should have audio output");
        assert_eq!(out.frames(), frames);
        assert_eq!(out.channels(), 2);

        // All samples should be zero when no consumer is connected
        for &sample in out.as_raw() {
            assert_eq!(
                sample, 0.0,
                "TrackBus with no consumer should output silence"
            );
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_track_bus_reads_from_consumer() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let (mut producer, consumer) = rtrb::RingBuffer::new(1024);

        // Push known data into the ring buffer
        let frames = 32;
        let channels = 1;
        let total_samples = frames * channels;
        for i in 0..total_samples {
            producer.push((i as f32) * 0.1).expect("should push");
        }

        let mut node = TrackBusNode::new(Some(crate::graph::SendConsumer(consumer)));
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, channels, 0);

        let batch = DataBatch::default();
        let outputs = node.process_buffer(batch, frames, &mut pool, &context);
        let out = outputs[0].as_audio().expect("should have audio output");

        for (i, &sample) in out.as_raw().iter().enumerate() {
            let expected = (i as f32) * 0.1;
            assert!(
                (sample - expected).abs() < 1e-6,
                "Sample {i}: expected {expected}, got {sample}"
            );
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_track_bus_output_dimensions_match_context() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = TrackBusNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(48000.0, 2, 0);
        let frames = 128;

        let batch = DataBatch::default();
        let outputs = node.process_buffer(batch, frames, &mut pool, &context);
        let out = outputs[0].as_audio().expect("should have audio output");

        assert_eq!(out.frames(), frames, "Frames should match");
        assert_eq!(out.channels(), 2, "Channels should match context");
        assert_eq!(
            out.as_raw().len(),
            frames * 2,
            "Raw length = frames * channels"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_track_bus_partial_consumer_data() {
        // When the consumer has fewer samples than needed, remaining samples
        // should be zero (the buffer was zeroed initially).
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let (mut producer, consumer) = rtrb::RingBuffer::new(1024);

        // Push only 10 samples but request 32 frames
        for i in 0..10 {
            producer.push((i as f32) * 0.05).expect("should push");
        }

        let mut node = TrackBusNode::new(Some(crate::graph::SendConsumer(consumer)));
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 32;

        let batch = DataBatch::default();
        let outputs = node.process_buffer(batch, frames, &mut pool, &context);
        let out = outputs[0].as_audio().expect("should have audio output");
        let raw = out.as_raw();

        // First 10 samples should have data
        for (i, &sample) in raw.iter().enumerate().take(10) {
            let expected = (i as f32) * 0.05;
            assert!(
                (sample - expected).abs() < 1e-6,
                "Sample {i}: expected {expected}, got {sample}"
            );
        }
        // Remaining samples should be zero
        for (i, &sample) in raw.iter().enumerate().skip(10) {
            assert!(
                sample.abs() < f32::EPSILON,
                "Sample {i} should be zero, got {sample}"
            );
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
