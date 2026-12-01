use audio_engine_macros::audio_node;

use crate::{
    dsp::mtdm::{MtdmLockTracker, MtdmStatus},
    graph::{AudioBufferPool, ProcessContext},
};

/// Measures round-trip hardware latency with a 13-tone MTDM probe.
///
/// Continuously transmits a phase-locked MTDM stimulus on `hardware_out` and
/// demodulates `hardware_in` without mutexes or heap allocations.
#[audio_node]
#[node(name = "HardwarePing", doc = "docs/modules/hardware_ping.md")]
#[inputs(
    in_port(Audio, required, doc = "Input"),
    hardware_in(Audio, doc = "Hardware In")
)]
#[outputs(
    out(Audio, required, doc = "Output"),
    hardware_out(Audio, doc = "Hardware Out")
)]
#[derive(Debug, Default)]
pub struct HardwarePingNode {
    /// Rounded round-trip latency in samples reported to the PDC graph.
    pub latency: u32,
    /// Whether MTDM stimulus transmission has started.
    pub ping_sent: bool,
    /// Total elapsed frames since measurement started (saturating).
    pub ping_timer: u32,
    /// Sub-sample round-trip latency in frames once locked.
    pub fractional_latency_frames: f64,
    /// Whether the measured hardware path inverts signal polarity (`180 deg`).
    pub polarity_inverted: bool,
    /// Current MTDM convergence status.
    pub measurement_status: MtdmStatus,
    tracker: MtdmLockTracker,
}

impl HardwarePingNode {
    /// Configures the internal MTDM demodulator for the active audio sample rate.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        self.tracker.set_sample_rate(sample_rate as f32);
    }

    /// Returns `true` once the MTDM measurement has cleanly converged and locked.
    #[must_use]
    #[inline]
    pub const fn is_locked(&self) -> bool {
        self.tracker.locked_report().is_some()
    }

    pub(crate) fn process(
        &mut self,
        inputs: HardwarePingNodeInputs,
        outputs: &mut HardwarePingNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        self.tracker.set_sample_rate(ctx.sample_rate as f32);

        // Zero-copy pass-through on the main audio path.
        if let Some(in_buf) = inputs.in_port {
            outputs.set_out(in_buf, pool);
        } else {
            outputs.set_out(pool.get_audio_buffer_zeroed(frames, ctx.channels), pool);
        }

        // Continuously synthesize phase-locked 13-tone MTDM stimulus onto `hardware_out`.
        let mut hw_out = pool.get_audio_buffer_zeroed(frames, ctx.channels);
        if frames > 0 && ctx.channels > 0 {
            self.tracker
                .synthesize_interleaved(hw_out.as_raw_mut(), frames, ctx.channels);
            self.ping_sent = true;
        }
        self.ping_timer = self.ping_timer.saturating_add(frames as u32);
        outputs.set_hardware_out(hw_out, pool);

        // Demodulate `hardware_in` through MTDM and lock once converged.
        if let Some(hw_in) = inputs.hardware_in {
            let locked_now =
                self.tracker
                    .demodulate_interleaved(hw_in.as_raw(), frames, hw_in.channels());
            pool.return_audio_buffer(hw_in);
            self.measurement_status = self.tracker.status();

            if let Some(report) = locked_now {
                let rounded = libm::round(report.delay_frames) as u32;
                self.latency = rounded;
                self.fractional_latency_frames = report.delay_frames;
                self.polarity_inverted = report.inverted;
                if let Some(q) = ctx.status_queue {
                    q.push(crate::status::StatusUpdate::HardwareLatency {
                        node_id: ctx.node_id,
                        latency_samples: rounded,
                    });
                }
            }
        } else {
            self.tracker.skip_disconnected_return();
            self.measurement_status = self.tracker.status();
        }
    }

    /// Resets measurement state and MTDM demodulator while preserving sample rate.
    pub const fn reset_impl(&mut self) {
        self.latency = 0;
        self.ping_sent = false;
        self.ping_timer = 0;
        self.fractional_latency_frames = 0.0;
        self.polarity_inverted = false;
        self.measurement_status = MtdmStatus::BelowThreshold;
        self.tracker.reset();
    }

    /// Returns the locked round-trip hardware latency in samples for PDC.
    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        self.latency
    }
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use super::*;
    use crate::{
        dsp::mtdm::synthesize_frame,
        graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    };

    #[test]
    fn test_hardware_ping_default_state() {
        let node = HardwarePingNode::default();
        assert_eq!(node.latency, 0);
        assert!(!node.ping_sent);
        assert_eq!(node.ping_timer, 0);
        assert_eq!(node.fractional_latency_frames, 0.0);
        assert!(!node.polarity_inverted);
        assert_eq!(node.measurement_status, MtdmStatus::BelowThreshold);
        assert!(!node.is_locked());
    }

    #[test]
    fn test_hardware_ping_latency_samples() {
        let mut node = HardwarePingNode::default();
        assert_eq!(node.latency_samples_impl(), 0);
        node.latency = 42;
        assert_eq!(node.latency_samples_impl(), 42);
    }

    #[test]
    fn test_hardware_ping_sends_mtdm_stimulus_on_first_process() {
        let mut node = HardwarePingNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 48_000.0,
            ..ProcessContext::default()
        };

        let in_buf = pool.get_audio_buffer_zeroed(64, 1);
        let hw_in = pool.get_audio_buffer_zeroed(64, 1);
        let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Audio(hw_in)]);

        let out = node.process_buffer(batch, 64, &mut pool, &ctx);

        assert!(node.ping_sent, "Stimulus should be sent on first process");
        assert_eq!(node.ping_timer, 64);
        assert_eq!(out.len(), 2);

        let hw_out = out
            .get(1)
            .expect("hardware_out missing")
            .as_audio()
            .expect("hardware_out must be audio");
        for (i, &sample) in hw_out.as_raw().iter().enumerate() {
            let expected = synthesize_frame(i as u64);
            assert!(
                (sample - expected).abs() < 1e-6,
                "MTDM stimulus mismatch at frame {i}: got {sample}, expected {expected}"
            );
        }
        pool.return_data_batch(out);
    }

    #[test]
    fn test_hardware_ping_pass_through_silence() {
        let mut node = HardwarePingNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };

        let batch = DataBatch::default();
        let out = node.process_buffer(batch, 32, &mut pool, &ctx);

        if let Some(DataValue::Audio(buf)) = out.get(0) {
            for &sample in buf.as_raw() {
                assert!(
                    sample.abs() < f32::EPSILON,
                    "Expected silence when no input, got {sample}"
                );
            }
        } else {
            panic!("Expected Audio output at index 0");
        }
        pool.return_data_batch(out);
    }

    #[test]
    fn test_hardware_ping_timer_accumulates_across_blocks() {
        let mut node = HardwarePingNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };

        let out1 = node.process_buffer(DataBatch::default(), 64, &mut pool, &ctx);
        pool.return_data_batch(out1);
        assert_eq!(node.ping_timer, 64);

        let out2 = node.process_buffer(DataBatch::default(), 128, &mut pool, &ctx);
        pool.return_data_batch(out2);
        assert_eq!(node.ping_timer, 192);
    }

    #[test]
    fn test_hardware_ping_converges_and_does_not_overwrite_locked_latency() {
        const DELAY_SAMPLES: usize = 317;
        const BLOCK_FRAMES: usize = 128;

        let mut node = HardwarePingNode::default();
        node.activate(48_000.0, BLOCK_FRAMES);
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 48_000.0,
            ..ProcessContext::default()
        };

        let mut loopback_ring: Vec<f32> = vec![0.0; DELAY_SAMPLES];
        let mut cursor = 0usize;

        for _ in 0..300 {
            let mut hw_in = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 1);
            for sample in hw_in.as_raw_mut() {
                *sample = -0.25 * loopback_ring[cursor];
                cursor = (cursor + 1) % DELAY_SAMPLES;
            }
            let in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 1);
            let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Audio(hw_in)]);
            let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);

            let hw_out = out
                .get(1)
                .expect("hardware_out missing")
                .as_audio()
                .expect("hardware_out must be audio");
            // Write current block's hw_out back into the circular delay buffer.
            let mut write_cursor =
                (cursor + DELAY_SAMPLES - (BLOCK_FRAMES % DELAY_SAMPLES)) % DELAY_SAMPLES;
            for &sample in hw_out.as_raw() {
                loopback_ring[write_cursor] = sample;
                write_cursor = (write_cursor + 1) % DELAY_SAMPLES;
            }
            pool.return_data_batch(out);
            if node.is_locked() {
                break;
            }
        }

        assert!(node.is_locked(), "HardwarePingNode must lock onto loopback");
        assert_eq!(node.measurement_status, MtdmStatus::Resolved);
        assert_eq!(node.latency_samples_impl(), DELAY_SAMPLES as u32);
        assert!(node.polarity_inverted, "Inverted loopback must be flagged");
        assert!(
            libm::fabs(node.fractional_latency_frames - (DELAY_SAMPLES as f64)) < 0.05,
            "Fractional delay mismatch: {}",
            node.fractional_latency_frames
        );

        // Feed loud garbage after lock — latency must NEVER be overwritten.
        let mut garbage = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 1);
        garbage.as_raw_mut().fill(1.0);
        let in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, 1);
        let batch = DataBatch::new(vec![DataValue::Audio(in_buf), DataValue::Audio(garbage)]);
        let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        pool.return_data_batch(out);

        assert_eq!(node.latency_samples_impl(), DELAY_SAMPLES as u32);
        assert_eq!(node.measurement_status, MtdmStatus::Resolved);
    }
}
