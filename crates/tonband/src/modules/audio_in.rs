use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferPool, ProcessContext};

/// A node that provides live hardware audio input.
#[audio_node]
#[node(name = "AudioIn", doc = "docs/modules/audio_in.md", source)]
#[outputs(out(Audio, required, doc = "Live Hardware Input"))]
#[derive(Debug, Default)]
pub struct AudioInNode {}

impl AudioInNode {
    // The macro-generated `process_buffer` invokes this via method syntax, so a
    // receiver is required even though `AudioInNode` is stateless.
    #[expect(
        clippy::unused_self,
        reason = "macro-generated process_buffer invokes this via method syntax; AudioInNode is stateless"
    )]
    pub(crate) fn process(
        &self,
        _inputs: AudioInNodeInputs,
        outputs: &mut AudioInNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        if let Some(hardware) = ctx.hardware_input {
            outputs.set_out(hardware.clone_with_pool(pool), pool);
        } else {
            let mut buf = pool.get_audio_buffer_zeroed(frames, ctx.channels);
            buf.silent = true;
            outputs.set_out(buf, pool);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_audio_in_default() {
        let node = AudioInNode::default();
        // AudioInNode has no fields, just verify it constructs
        let _debug_output = format!("{node:?}");
    }

    #[test]
    fn test_audio_in_no_hardware_produces_silence() {
        let mut node = AudioInNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 2,
            ..ProcessContext::default()
        };

        let batch = DataBatch::default();
        let out = node.process_buffer(batch, 64, &mut pool, &ctx);

        assert_eq!(out.len(), 1);
        if let Some(DataValue::Audio(buf)) = out.get(0) {
            assert_eq!(buf.frames(), 64);
            assert_eq!(buf.channels(), 2);
            // Should be silent
            for &sample in buf.as_raw() {
                assert!(
                    sample.abs() < f32::EPSILON,
                    "Expected silence without hardware input, got {sample}"
                );
            }
        } else {
            panic!("Expected Audio output");
        }
    }

    #[test]
    fn test_audio_in_no_hardware_silent_flag() {
        let mut node = AudioInNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };

        let batch = DataBatch::default();
        let out = node.process_buffer(batch, 128, &mut pool, &ctx);

        if let Some(DataValue::Audio(buf)) = out.get(0) {
            assert!(
                buf.silent,
                "Buffer should be marked silent without hardware input"
            );
        } else {
            panic!("Expected Audio output");
        }
    }

    #[test]
    fn test_audio_in_mono_output_correct_size() {
        let mut node = AudioInNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };

        let batch = DataBatch::default();
        let out = node.process_buffer(batch, 256, &mut pool, &ctx);

        if let Some(DataValue::Audio(buf)) = out.get(0) {
            assert_eq!(buf.frames(), 256);
            assert_eq!(buf.channels(), 1);
            assert_eq!(buf.as_raw().len(), 256);
        } else {
            panic!("Expected Audio output");
        }
    }

    #[test]
    fn test_audio_in_stereo_output_correct_size() {
        let mut node = AudioInNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 2,
            ..ProcessContext::default()
        };

        let batch = DataBatch::default();
        let out = node.process_buffer(batch, 128, &mut pool, &ctx);

        if let Some(DataValue::Audio(buf)) = out.get(0) {
            assert_eq!(buf.frames(), 128);
            assert_eq!(buf.channels(), 2);
            assert_eq!(buf.as_raw().len(), 256);
        } else {
            panic!("Expected Audio output");
        }
    }
}
