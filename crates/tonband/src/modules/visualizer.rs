use audio_engine_macros::audio_node;
use rtrb::Producer;

use crate::graph::{AudioBufferPool, ProcessContext, SendProducer};

/// Audio node that analyzes audio signal and sends spectrum data to UI via a `RingBuffer`.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "Visualizer",
    doc = "docs/modules/visualizer.md",
    cannot_cluster
)]
#[inputs(r#in(Audio, required, doc = "Audio input for visualization."))]
#[outputs(out(Audio, required, doc = "Passthrough audio output."))]
pub struct VisualizerNode {
    /// Producer end of the ring buffer.
    pub producer: Option<SendProducer<f32>>,
    /// Whether visualization extraction is manually bypassed.
    pub is_bypassed: bool,
}

// SAFETY: producer mutated only via &mut self in process(); no interior mutability exposed.
unsafe impl Sync for VisualizerNode {}

impl VisualizerNode {
    /// Creates a new `VisualizerNode` with the given ring buffer producer.
    #[must_use]
    pub fn new(producer: Option<Producer<f32>>) -> Self {
        Self {
            producer: producer.map(SendProducer),
            is_bypassed: false,
        }
    }
}

impl Default for VisualizerNode {
    fn default() -> Self {
        Self::new(None)
    }
}

impl VisualizerNode {
    #[must_use]
    pub const fn subsystem_role_impl(&self) -> crate::graph::NodeSubsystemRole {
        crate::graph::NodeSubsystemRole::UiTelemetrySink
    }

    #[must_use]
    pub const fn is_bypassed_impl(&self) -> bool {
        self.is_bypassed
    }

    pub const fn set_bypass_impl(&mut self, bypass: bool) {
        self.is_bypassed = bypass;
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn get_midi_output_impl(
        &mut self,
    ) -> Option<alloc::vec::Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    pub(crate) fn process(
        &mut self,
        inputs: VisualizerNodeInputs,
        outputs: &mut VisualizerNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        if let Some(mut cloned_buf) = inputs.r#in {
            cloned_buf.bake_gain();
            let is_silent = cloned_buf.is_silent();

            if let Some(producer) = self.producer.as_mut() {
                let raw = cloned_buf.as_raw();
                let channels = cloned_buf.channels().max(1);
                let frame_count = raw.len() / channels;
                if frame_count > 0
                    && let Ok(mut chunk) = producer.0.write_chunk(frame_count)
                {
                    let (first, second) = chunk.as_mut_slices();
                    let first_len = first.len();
                    if is_silent {
                        if first_len >= frame_count {
                            first[..frame_count].fill(0.0);
                        } else {
                            first.fill(0.0);
                            second[..(frame_count - first_len)].fill(0.0);
                        }
                    } else if channels == 1 {
                        if first_len >= frame_count {
                            first[..frame_count].copy_from_slice(&raw[..frame_count]);
                        } else {
                            first.copy_from_slice(&raw[..first_len]);
                            second[..(frame_count - first_len)]
                                .copy_from_slice(&raw[first_len..frame_count]);
                        }
                    } else {
                        let inv_channels = 1.0 / (channels as f32);
                        let write_mono = |dst: &mut [f32], start_frame: usize| {
                            for (offset, slot) in dst.iter_mut().enumerate() {
                                let base = (start_frame + offset) * channels;
                                let mut sum = 0.0f32;
                                for ch in 0..channels {
                                    sum += raw[base + ch];
                                }
                                *slot = sum * inv_channels;
                            }
                        };
                        if first_len >= frame_count {
                            write_mono(&mut first[..frame_count], 0);
                        } else {
                            write_mono(first, 0);
                            write_mono(&mut second[..(frame_count - first_len)], first_len);
                        }
                    }
                    chunk.commit_all();
                }
            }
            outputs.set_out(cloned_buf, pool);
        } else {
            outputs.set_out(pool.get_audio_buffer_zeroed(frames, context.channels), pool);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        GraphNode,
        graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext},
    };

    #[test]
    fn test_visualizer_passthrough() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut node = VisualizerNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        let mut input_buf = pool.get_audio_buffer(128, 2);
        for (i, v) in input_buf.as_raw_mut().iter_mut().enumerate() {
            *v = i as f32;
        }

        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(input_buf));

        let output = node.process_buffer(inputs, 128, &mut pool, &context);
        assert_eq!(output.len(), 1);
        if let DataValue::Audio(out_buf) = &output[0] {
            assert_eq!(out_buf.frames(), 128);
            for (i, v) in out_buf.as_raw().iter().enumerate() {
                assert_eq!(*v, i as f32);
            }
        } else {
            panic!("Expected audio output");
        }
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_visualizer_attribute() {
        #[audio_node]
        #[derive(Debug, Default)]
        #[node(name = "TestVis", doc = "docs/modules/test_vis.md")]
        #[inputs(r#in(Audio, required, doc = "in"))]
        #[outputs(out(Audio, required, doc = "out"))]
        #[visualizer(decimation = 1)]
        struct TestVisNode;

        impl TestVisNode {
            // NOLINT: `#[audio_node]` macro requires `&mut self` on `process()`.
            #[expect(
                clippy::needless_pass_by_ref_mut,
                clippy::unused_self,
                reason = "#[audio_node] macro requires a &mut self receiver; this trivial test node neither reads nor mutates self"
            )]
            pub(crate) fn process(
                &mut self,
                inputs: TestVisNodeInputs,
                outputs: &mut TestVisNodeOutputsWriter,
                _frames: usize,
                pool: &mut AudioBufferPool,
                _context: &ProcessContext<'_>,
            ) {
                if let Some(buf) = inputs.r#in {
                    outputs.set_out(buf.clone_with_pool(pool), pool);
                }
            }
        }

        let mut node = TestVisNode::default();
        node.activate(48_000.0, 64);
        let mut pool = AudioBufferPool::new();
        let ipc_queue = crossbeam_queue::ArrayQueue::new(4);
        let ctx = ProcessContext {
            channels: 2,
            sample_rate: 48_000.0,
            ipc_status_queue: Some(&ipc_queue),
            ..Default::default()
        };
        let mut in_buf = pool.get_audio_buffer(16, 2);
        in_buf.as_raw_mut().fill(0.5);
        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(in_buf));

        #[cfg(feature = "std")]
        let _rt_guard = crate::safety::RealTimeGuard::new();
        let out_batch = node.process_buffer(batch, 16, &mut pool, &ctx);
        out_batch.return_to_pool(&mut pool);
        let emitted = ipc_queue
            .pop()
            .expect("VisualizerReady must be emitted in RT");
        match emitted {
            crate::commands::IpcStatus::VisualizerReady { shared_buffer, .. } => {
                assert_eq!(shared_buffer.len(), 32);
                assert!((shared_buffer[0] - 0.5).abs() < f32::EPSILON);
            }
            other => panic!("unexpected IPC status: {other:?}"),
        }
    }

    #[test]
    fn test_visualizer_no_input_produces_zeroed_output() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = VisualizerNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();
        let frames = 64;

        // No input provided
        let inputs = DataBatch::default();
        let output = node.process_buffer(inputs, frames, &mut pool, &context);
        assert_eq!(output.len(), 1);
        if let DataValue::Audio(out_buf) = &output[0] {
            assert_eq!(out_buf.frames(), frames);
            for &v in out_buf.as_raw() {
                assert!(
                    v.abs() < f32::EPSILON,
                    "No-input visualizer should output zero, got {v}"
                );
            }
        } else {
            panic!("Expected audio output");
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_visualizer_sends_data_to_ring_buffer() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let (producer, mut consumer) = rtrb::RingBuffer::new(512);
        let mut node = VisualizerNode::new(Some(producer));
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        let frames = 64;
        let channels = context.channels;
        let mut input_buf = pool.get_audio_buffer(frames, channels);
        for (i, v) in input_buf.as_raw_mut().iter_mut().enumerate() {
            *v = (i as f32) * 0.1;
        }

        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(input_buf));

        let _output = node.process_buffer(inputs, frames, &mut pool, &context);

        // Read from the consumer and verify mono-downmixed frames were sent (1 sample per frame,
        // preventing stereo interleaving from shifting FFT frequencies down by an octave).
        let mut received = Vec::new();
        while let Ok(val) = consumer.pop() {
            received.push(val);
        }
        assert_eq!(
            received.len(),
            frames,
            "Ring buffer should receive {frames} mono frames, got {}",
            received.len()
        );
        for (frame_idx, &val) in received.iter().enumerate() {
            let mut sum = 0.0f32;
            for ch in 0..channels {
                sum += ((frame_idx * channels + ch) as f32) * 0.1;
            }
            let expected = sum / (channels as f32);
            assert!(
                (val - expected).abs() < 1e-5,
                "Ring buffer frame {frame_idx}: expected {expected}, got {val}"
            );
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_visualizer_default_has_no_producer() {
        let node = VisualizerNode::default();
        assert!(
            node.producer.is_none(),
            "Default visualizer should have no producer"
        );
    }
}
