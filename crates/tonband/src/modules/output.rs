use audio_engine_macros::audio_node;
use rtrb::Producer;

use crate::graph::{AudioBufferPool, ProcessContext};

/// Time constant (seconds) for per-sample gain/pan smoothing on `OutputNode`.
const OUTPUT_SMOOTH_TAU_SECS: f32 = 0.005;
const OUTPUT_SMOOTH_SNAP_EPS: f32 = 1e-6;

#[derive(Debug)]
#[audio_node]
#[node(name = "Output", doc = "docs/modules/output.md", cannot_cluster)]
#[inputs(
    r#in(Audio, required, doc = "System Audio Output."),
    aux_in(Audio, doc = "Auxiliary/Preview Audio Input."),
    gain(Control, default = 1.0, min = 0.0, max = 2.0, doc = "Gain"),
    pan(Control, default = 0.0, min = -1.0, max = 1.0, doc = "Pan")
)]
#[outputs(out(Audio, doc = "Passthrough."))]
/// A node that sends audio data to a ring buffer for system output.
/// It also acts as a passthrough node.
pub struct OutputNode {
    /// The ring buffer producer used to send audio data.
    pub producer: Option<Producer<f32>>,
    pub gain: f32,
    pub pan: f32,
    smoothed_gain: f32,
    smoothed_pan: f32,
    smoothing_initialized: bool,
}

// SAFETY: producer mutated only via &mut self in process(); no interior mutability exposed.
unsafe impl Sync for OutputNode {}

impl Default for OutputNode {
    fn default() -> Self {
        Self::new(None)
    }
}

impl OutputNode {
    /// Creates a new `OutputNode`.
    ///
    /// # Arguments
    /// * `producer` - Optional ring buffer producer to send audio to.
    #[must_use]
    pub const fn new(producer: Option<Producer<f32>>) -> Self {
        Self {
            producer,
            gain: 1.0,
            pan: 0.0,
            smoothed_gain: 1.0,
            smoothed_pan: 0.0,
            smoothing_initialized: false,
        }
    }

    pub(crate) const fn reset_impl(&mut self) {
        self.smoothing_initialized = false;
        self.smoothed_gain = self.gain;
        self.smoothed_pan = self.pan;
    }

    pub(crate) fn process(
        &mut self,
        inputs: OutputNodeInputs,
        outputs: &mut OutputNodeOutputsWriter,
        _frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let target_gain = inputs.gain.base();
        let target_pan = inputs.pan.base();
        self.gain = target_gain;
        self.pan = target_pan;
        if !self.smoothing_initialized {
            self.smoothed_gain = target_gain;
            self.smoothed_pan = target_pan;
            self.smoothing_initialized = true;
        }

        let mixed = match (inputs.r#in, inputs.aux_in) {
            (Some(mut buf_in), Some(mut buf_aux)) => {
                buf_in.bake_gain();
                buf_aux.bake_gain();
                let mut out_buf = pool.get_audio_buffer(buf_in.frames(), buf_in.channels());
                let raw_out = out_buf.as_raw_mut();
                let raw_in = buf_in.as_raw();
                let raw_aux = buf_aux.as_raw();
                let len = raw_out.len().min(raw_in.len()).min(raw_aux.len());
                for i in 0..len {
                    raw_out[i] = raw_in[i] + raw_aux[i];
                }
                pool.return_audio_buffer(buf_in);
                pool.return_audio_buffer(buf_aux);
                Some(out_buf)
            }
            (Some(buf), None) | (None, Some(buf)) => Some(buf),
            (None, None) => None,
        };

        if let Some(mut buffer) = mixed {
            let needs_ramp = (self.smoothed_gain - target_gain).abs() > OUTPUT_SMOOTH_SNAP_EPS
                || (self.smoothed_pan - target_pan).abs() > OUTPUT_SMOOTH_SNAP_EPS;
            if needs_ramp {
                buffer.bake_gain();
                let sr = (context.sample_rate as f32).max(1.0);
                let alpha = 1.0 - libm::expf(-1.0 / (OUTPUT_SMOOTH_TAU_SECS * sr));
                let channels = buffer.channels().max(1);
                let frames = buffer.frames();
                let raw = buffer.as_raw_mut();
                let mut g = self.smoothed_gain;
                let mut p = self.smoothed_pan;
                for frame in 0..frames {
                    g += (target_gain - g) * alpha;
                    p += (target_pan - p) * alpha;
                    let base = frame * channels;
                    if channels >= 2 {
                        let angle = (p.clamp(-1.0, 1.0) + 1.0) * core::f32::consts::FRAC_PI_4;
                        let lg = g * libm::cosf(angle) * core::f32::consts::SQRT_2;
                        let rg = g * libm::sinf(angle) * core::f32::consts::SQRT_2;
                        raw[base] *= lg;
                        raw[base + 1] *= rg;
                        for ch in 2..channels {
                            raw[base + ch] *= g;
                        }
                    } else {
                        raw[base] *= g;
                    }
                }
                self.smoothed_gain = if (target_gain - g).abs() <= OUTPUT_SMOOTH_SNAP_EPS {
                    target_gain
                } else {
                    g
                };
                self.smoothed_pan = if (target_pan - p).abs() <= OUTPUT_SMOOTH_SNAP_EPS {
                    target_pan
                } else {
                    p
                };
            } else if (self.gain - 1.0).abs() > OUTPUT_SMOOTH_SNAP_EPS
                || self.pan.abs() > OUTPUT_SMOOTH_SNAP_EPS
            {
                buffer.set_gain(buffer.gain * self.gain);
                buffer.set_pan(self.pan);
                buffer.bake_gain();
            }
            if let Some(producer) = self.producer.as_mut() {
                let raw = buffer.as_raw();
                let count = raw.len();
                if count > 0
                    && let Ok(mut chunk) = producer.write_chunk(count)
                {
                    let (a, b) = chunk.as_mut_slices();
                    if a.len() >= count {
                        a[..count].copy_from_slice(raw);
                    } else {
                        a.copy_from_slice(&raw[..a.len()]);
                        b[..count - a.len()].copy_from_slice(&raw[a.len()..]);
                    }
                    chunk.commit_all();
                }
            }
            outputs.set_out(buffer, pool);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode, node::NodeImplFallback};

    #[test]
    fn test_output_node_default_has_no_producer() {
        let node = OutputNode::default();
        assert!(node.producer.is_none());
        assert!((node.gain - 1.0).abs() < f32::EPSILON);
        assert!((node.pan - 0.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_output_node_passthrough_without_producer() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = OutputNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();

        let mut in_buf = pool.get_audio_buffer(64, 1);
        let raw = in_buf.as_raw_mut();
        for (i, val) in raw.iter_mut().enumerate().take(64) {
            *val = (i as f32) * 0.01;
        }

        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(in_buf));

        let output = node.process_buffer(batch, 64, &mut pool, &ctx);
        assert_eq!(output.len(), 1);
        if let DataValue::Audio(buf) = &output[0] {
            assert_eq!(buf.frames(), 64);
            // Verify passthrough preserves data
            let out_raw = buf.as_raw();
            assert!((out_raw[10] - 0.1).abs() < 1e-5);
        } else {
            panic!("Expected audio output from passthrough");
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_output_node_writes_to_ring_buffer() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let (producer, consumer) = rtrb::RingBuffer::new(1024);
        let mut node = OutputNode::new(Some(producer));
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::default();

        let mut in_buf = pool.get_audio_buffer(32, 1);
        let raw = in_buf.as_raw_mut();
        raw.fill(0.5);

        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(in_buf));

        let _output = node.process_buffer(batch, 32, &mut pool, &ctx);

        // Verify ring buffer received the data
        assert!(
            consumer.slots() >= 32,
            "Ring buffer should have received 32 samples"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_output_node_latency_is_zero() {
        let node = OutputNode::default();
        assert_eq!(node.latency_samples_impl(), 0);
    }

    #[test]
    fn test_output_node_active_voices_is_zero() {
        let node = OutputNode::default();
        assert_eq!(node.active_voices_impl(), 0);
    }

    #[test]
    fn test_output_node_smooths_gain_step_and_bakes_aux_gain() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = OutputNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 48_000.0,
            channels: 2,
            ..ProcessContext::default()
        };

        // Block 1 snaps initial gain = 1.0 and mixes in (gain 0.5) + aux_in (gain 0.25) = 0.75.
        let mut b_in = pool.get_audio_buffer(16, 2);
        b_in.as_raw_mut().fill(1.0);
        b_in.set_gain(0.5);
        let mut b_aux = pool.get_audio_buffer(16, 2);
        b_aux.as_raw_mut().fill(1.0);
        b_aux.set_gain(0.25);
        let mut batch1 = DataBatch::default();
        batch1.push(DataValue::Audio(b_in));
        batch1.push(DataValue::Audio(b_aux));
        batch1.push(DataValue::Control(1.0));
        batch1.push(DataValue::Control(0.0));
        let mut out1 = node.process_buffer(batch1, 16, &mut pool, &ctx);
        match &mut out1[0] {
            DataValue::Audio(b) => {
                b.bake_gain();
                assert!((b.as_raw()[0] - 0.75).abs() < 1e-4);
            }
            other => panic!("expected audio, got {other:?}"),
        }
        out1.return_to_pool(&mut pool);

        // Block 2 steps gain 1.0 -> 0.0: first sample must ramp smoothly, not step straight to 0.
        let mut b_in2 = pool.get_audio_buffer(32, 2);
        b_in2.as_raw_mut().fill(1.0);
        let mut batch2 = DataBatch::default();
        batch2.push(DataValue::Audio(b_in2));
        batch2.push(DataValue::None);
        batch2.push(DataValue::Control(0.0));
        batch2.push(DataValue::Control(0.0));
        let out2 = node.process_buffer(batch2, 32, &mut pool, &ctx);
        match &out2[0] {
            DataValue::Audio(out2_buf) => {
                let first = out2_buf.as_raw()[0];
                let last = out2_buf.as_raw()[out2_buf.as_raw().len() - 1];
                assert!(
                    first > 0.9 && first < 1.0,
                    "expected smooth ramp start, got {first}"
                );
                assert!(
                    last < first,
                    "expected monotonic downward ramp: first={first}, last={last}"
                );
            }
            other => panic!("expected audio, got {other:?}"),
        }
        out2.return_to_pool(&mut pool);

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
