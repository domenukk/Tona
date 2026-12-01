use audio_engine_macros::audio_node;

use crate::{buffer_pool::AudioBufferPool, graph::ProcessContext};

/// A central clock that synchronizes multi-track playback.
/// Drives parallel per-track topological processing loops.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "Arranger Clock",
    doc = "docs/modules/arranger_clock.md",
    source
)]
#[outputs(
    phase(Control, required, doc = "Fractional beat phase"),
    beat(Control, required, doc = "Absolute beat count")
)]
pub struct ArrangerClockNode {
    pub position: f64,
    #[parameter(default = 1.0, min = 0.25, max = 4.0, label = "Rate")]
    pub rate: f32,
}

impl Default for ArrangerClockNode {
    fn default() -> Self {
        Self::new()
    }
}

impl ArrangerClockNode {
    /// Creates a new `ArrangerClockNode`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            position: 0.0,
            rate: 1.0,
        }
    }

    pub(crate) fn process(
        &mut self,
        _inputs: ArrangerClockNodeInputs,
        outputs: &mut ArrangerClockNodeOutputsWriter,
        _frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        let rate = if self.rate.is_finite() {
            f64::from(self.rate.clamp(0.25, 4.0))
        } else {
            1.0
        };
        self.position = ctx.transport.position * rate;

        // Output the current transport beat and phase (fractional beat)
        let phase = (self.position % 1.0) as f32;
        let beat = self.position as f32;

        outputs.set_phase(phase, pool);
        outputs.set_beat(beat, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{
        AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, transport::Transport,
    };

    #[test]
    fn test_arranger_clock_outputs_transport_position() {
        // The clock should output the transport position as beat and phase.
        let mut node = ArrangerClockNode::new();
        let mut pool = AudioBufferPool::new();
        let transport = Transport {
            position: 5.75,
            ..Transport::default()
        };
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            transport: &transport,
            ..ProcessContext::default()
        };

        let batch = DataBatch::default();
        let out = node.process_buffer(batch, 64, &mut pool, &ctx);

        // Beat output should be 5.75 (truncated to f32)
        if let Some(DataValue::Control(beat)) = out.get(1) {
            assert!(
                (*beat - 5.75).abs() < 0.01,
                "Beat output should be ~5.75, got {beat}"
            );
        } else {
            panic!("Expected Control output for beat");
        }

        // Phase output should be 0.75 (fractional part)
        if let Some(DataValue::Control(phase)) = out.get(0) {
            assert!(
                (*phase - 0.75).abs() < 0.01,
                "Phase output should be ~0.75, got {phase}"
            );
        } else {
            panic!("Expected Control output for phase");
        }

        assert_eq!(node.position, 5.75);
    }

    #[test]
    fn test_arranger_clock_zero_position() {
        let mut node = ArrangerClockNode::new();
        let mut pool = AudioBufferPool::new();
        let transport = Transport {
            position: 0.0,
            ..Transport::default()
        };
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            transport: &transport,
            ..ProcessContext::default()
        };

        let batch = DataBatch::default();
        let out = node.process_buffer(batch, 64, &mut pool, &ctx);

        if let Some(DataValue::Control(beat)) = out.get(1) {
            assert_eq!(*beat, 0.0, "Zero position should output beat=0");
        }
        if let Some(DataValue::Control(phase)) = out.get(0) {
            assert_eq!(*phase, 0.0, "Zero position should output phase=0");
        }
    }

    #[test]
    fn test_arranger_clock_default_state() {
        let node = ArrangerClockNode::new();
        assert_eq!(node.position, 0.0);
    }

    #[test]
    fn test_arranger_clock_large_position() {
        let mut node = ArrangerClockNode::new();
        let mut pool = AudioBufferPool::new();
        let transport = Transport {
            position: 100.25,
            ..Transport::default()
        };
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            transport: &transport,
            ..ProcessContext::default()
        };

        let batch = DataBatch::default();
        let out = node.process_buffer(batch, 64, &mut pool, &ctx);

        if let Some(DataValue::Control(phase)) = out.get(0) {
            assert!(
                (*phase - 0.25).abs() < 0.01,
                "Phase for position 100.25 should be ~0.25, got {phase}"
            );
        } else {
            panic!("Expected Control output for phase");
        }
    }

    #[test]
    fn test_arranger_clock_updates_position_field() {
        let mut node = ArrangerClockNode::new();
        let mut pool = AudioBufferPool::new();

        // Process with position 3.5
        let transport1 = Transport {
            position: 3.5,
            ..Transport::default()
        };
        let ctx1 = ProcessContext {
            channels: 1,
            transport: &transport1,
            ..ProcessContext::default()
        };
        let out1 = node.process_buffer(DataBatch::default(), 64, &mut pool, &ctx1);
        pool.return_data_batch(out1);
        assert_eq!(node.position, 3.5);

        // Process with position 7.0 (updates)
        let transport2 = Transport {
            position: 7.0,
            ..Transport::default()
        };
        let ctx2 = ProcessContext {
            channels: 1,
            transport: &transport2,
            ..ProcessContext::default()
        };
        let out2 = node.process_buffer(DataBatch::default(), 64, &mut pool, &ctx2);
        pool.return_data_batch(out2);
        assert_eq!(node.position, 7.0);
    }
}
