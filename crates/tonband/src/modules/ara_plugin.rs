use audio_engine_macros::audio_node;

#[cfg(feature = "cxx")]
use super::ara::ara_bridge::AraDocumentController;
use crate::{ProcessContext, buffer_pool::AudioBufferPool};

/// `AraPluginNode` struct.
#[derive(Debug)]
#[audio_node]
#[node(name = "AraPlugin", doc = "docs/modules/ara_plugin.md")]
#[inputs(audio_in(Audio, required, doc = "Audio Input"))]
#[outputs(audio_out(Audio, required, doc = "Audio Output"))]
pub struct AraPluginNode {
    pub is_active: bool,
    #[cfg(feature = "cxx")]
    pub controller: Option<cxx::UniquePtr<AraDocumentController>>,
}

impl Default for AraPluginNode {
    fn default() -> Self {
        Self {
            is_active: true,
            #[cfg(feature = "cxx")]
            controller: None,
        }
    }
}

impl AraPluginNode {
    #[cfg(feature = "cxx")]
    pub fn set_rust_controller(&mut self, rust_controller: &super::ara::RustAraDocumentController) {
        if let Some(controller) = self.controller.as_mut()
            && let Some(pinned) = controller.as_mut()
        {
            super::ara::ara_bridge::set_rust_controller(pinned, rust_controller);
        }
    }

    pub(crate) fn process(
        &self,
        inputs: AraPluginNodeInputs,
        outputs: &mut AraPluginNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext<'_>,
    ) {
        if !self.is_active {
            if let Some(buf) = inputs.audio_in {
                let mut out_buf = pool.get_audio_buffer(frames, buf.channels());
                let len = buf.as_raw().len().min(out_buf.as_raw().len());
                out_buf.as_raw_mut()[..len].copy_from_slice(&buf.as_raw()[..len]);
                outputs.set_audio_out(out_buf, pool);
            } else {
                let empty = pool.get_audio_buffer_zeroed(frames, 2);
                outputs.set_audio_out(empty, pool);
            }
            return;
        }

        // Pass through audio
        if let Some(buf) = inputs.audio_in {
            let mut out_buf = pool.get_audio_buffer(frames, buf.channels());
            let len = buf.as_raw().len().min(out_buf.as_raw().len());
            out_buf.as_raw_mut()[..len].copy_from_slice(&buf.as_raw()[..len]);

            #[cfg(feature = "cxx")]
            if let Some(controller) = self.controller.as_ref()
                && let Some(c_ref) = controller.as_ref()
            {
                // SAFETY: CXX bridge ensures the function call is safe; `c_ref`
                // is a valid reference obtained from the `UniquePtr` above.
                super::ara::ara_bridge::process_audio_data(c_ref, 1, 0, frames as u64);
            }

            outputs.set_audio_out(out_buf, pool);
        } else {
            let empty = pool.get_audio_buffer_zeroed(frames, 2);
            outputs.set_audio_out(empty, pool);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        buffer_pool::AudioBufferPool,
        graph::{DataBatch, DataValue, ProcessContext, node::GraphNode},
    };

    #[test]
    fn test_ara_plugin_passthrough() {
        let mut node = AraPluginNode {
            is_active: true,
            ..Default::default()
        };
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        let frames = 128;
        let mut input_buf = pool.get_audio_buffer(frames, 2);

        for i in 0..frames {
            input_buf.as_raw_mut()[i] = (i as f32) * 0.01;
        }

        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(input_buf));

        let output = node.process_buffer(inputs, frames, &mut pool, &context);
        assert_eq!(output.len(), 1);

        if let DataValue::Audio(out_buf) = &output[0] {
            assert_eq!(out_buf.channels(), 2);
            for i in 0..frames {
                assert_eq!(out_buf.as_raw()[i], (i as f32) * 0.01);
            }
        } else {
            panic!("Expected Audio output");
        }
    }

    #[test]
    fn test_ara_plugin_inactive_passthrough() {
        let mut node = AraPluginNode {
            is_active: false,
            ..Default::default()
        };
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        let frames = 128;
        let mut input_buf = pool.get_audio_buffer(frames, 2);

        for i in 0..frames {
            input_buf.as_raw_mut()[i] = (i as f32) * 0.01;
        }

        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(input_buf));

        let output = node.process_buffer(inputs, frames, &mut pool, &context);
        assert_eq!(output.len(), 1);

        if let DataValue::Audio(out_buf) = &output[0] {
            assert_eq!(out_buf.channels(), 2);
            for i in 0..frames {
                assert_eq!(out_buf.as_raw()[i], (i as f32) * 0.01);
            }
        } else {
            panic!("Expected Audio output");
        }
    }

    #[test]
    fn test_ara_plugin_no_input() {
        let mut node = AraPluginNode {
            is_active: true,
            ..Default::default()
        };
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        let frames = 128;
        let inputs = DataBatch::default();

        let output = node.process_buffer(inputs, frames, &mut pool, &context);
        assert_eq!(output.len(), 1);

        if let DataValue::Audio(out_buf) = &output[0] {
            assert_eq!(out_buf.channels(), 2);
            for i in 0..frames {
                assert_eq!(out_buf.as_raw()[i], 0.0);
            }
        } else {
            panic!("Expected Audio output");
        }
    }

    #[test]
    fn test_ara_plugin_default_is_active() {
        let node = AraPluginNode::default();
        assert!(node.is_active, "ARA plugin should be active by default");
    }

    #[test]
    fn test_ara_plugin_inactive_no_input_produces_zeros() {
        let mut node = AraPluginNode {
            is_active: false,
            ..Default::default()
        };
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        let frames = 64;
        let inputs = DataBatch::default();
        let output = node.process_buffer(inputs, frames, &mut pool, &context);

        let out_buf = output[0].as_audio().unwrap();
        for &sample in out_buf.as_raw() {
            assert!(
                sample.abs() < f32::EPSILON,
                "Inactive with no input should produce zeros, got {sample}"
            );
        }
    }
}
