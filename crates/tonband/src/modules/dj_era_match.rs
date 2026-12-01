use audio_engine_macros::audio_node;

use crate::{
    AudioBufferPool, ProcessContext,
    fast_math::FastMathExt,
    graph::{DataValue, buffers::AudioBufferExt},
    modules::transient_shaper::TransientShaperNode,
};

#[audio_node]
#[node(name = "DjEraMatch", doc = "docs/modules/dj_era_match.md")]
#[inputs(
    in_signal(Audio, required, doc = "Input"),
    amount(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        label = "Amount",
        doc = "Era Match Amount"
    )
)]
#[outputs(out(Audio, required, doc = "Output"))]
#[derive(Debug)]
pub struct DjEraMatchNode {
    pub amount: f32,
    pub transient_shaper: TransientShaperNode,
    pub sample_rate: f32,
    pub rms_env: f32,
    pub smoothed_amount: f32,
    pub smoother_initialized: bool,
}

impl Default for DjEraMatchNode {
    fn default() -> Self {
        Self {
            amount: 0.5,
            transient_shaper: TransientShaperNode::default(),
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            rms_env: 0.0,
            smoothed_amount: 0.5,
            smoother_initialized: false,
        }
    }
}

impl DjEraMatchNode {
    pub(crate) fn process(
        &mut self,
        inputs: DjEraMatchNodeInputs,
        outputs: &mut DjEraMatchNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let channels = context.channels;
        self.sample_rate = context.sample_rate as f32;
        self.amount = inputs.amount.base().clamp(0.0, 1.0);
        let target_amount = self.amount;
        if !self.smoother_initialized {
            self.smoothed_amount = target_amount;
            self.smoother_initialized = true;
        }
        let smooth_alpha = 0.025_f32;

        let _guard = crate::dsp::ScopedFlushDenormal::new();

        let mut audio_buf = inputs.in_signal.unwrap_or_zeroed(frames, channels, pool);

        // Apply Transient Shaper for Punch
        self.transient_shaper.attack = 6.0 * self.amount;
        self.transient_shaper.sustain = 0.0;

        // Run the transient shaper via its GraphNode interface

        let mut ts_inputs = pool.get_data_batch(3);
        ts_inputs.push(DataValue::Audio(audio_buf.clone_with_pool(pool)));
        ts_inputs.push(DataValue::Control(self.transient_shaper.attack));
        ts_inputs.push(DataValue::Control(self.transient_shaper.sustain));

        let mut inner_ctx = *context;
        inner_ctx.param_slices = &crate::graph::context::EMPTY_PARAM_SLICES;
        inner_ctx.parameters = &[];

        let ts_outputs = crate::graph::GraphNode::process_buffer(
            &mut self.transient_shaper,
            ts_inputs,
            frames,
            pool,
            &inner_ctx,
        )
        .into_inner();

        if let Some(DataValue::Audio(ts_buf)) = ts_outputs.into_iter().next() {
            let old_buf = core::mem::replace(&mut audio_buf, ts_buf);
            pool.return_audio_buffer(old_buf);
        }

        // Auto-gain normalization + soft-clip harmonic excitation
        let target_rms = 0.25;
        let rms_attack = crate::fast_math::fast_exp(-1.0 / (100.0 * 0.001 * self.sample_rate));
        let rms_release = crate::fast_math::fast_exp(-1.0 / (500.0 * 0.001 * self.sample_rate));

        for frame in audio_buf.frames_iter_mut().take(frames) {
            self.smoothed_amount += smooth_alpha * (target_amount - self.smoothed_amount);
            let amt = self.smoothed_amount;
            let mut sum_sq = 0.0;
            for &s in frame.iter() {
                sum_sq += s * s;
            }
            let rms_in = (sum_sq / channels as f32).fast_sqrt().max(1e-6);

            if rms_in > self.rms_env {
                self.rms_env = rms_attack * self.rms_env + (1.0 - rms_attack) * rms_in;
            } else {
                self.rms_env = rms_release * self.rms_env + (1.0 - rms_release) * rms_in;
            }

            let mut auto_gain = target_rms / self.rms_env.max(0.01);
            // Limit makeup gain
            auto_gain = auto_gain.clamp(0.5, 4.0);

            // Mix auto-gain based on amount
            let gain = 1.0 * (1.0 - amt) + auto_gain * amt;

            for s in frame.iter_mut() {
                let mut x = *s;
                x *= gain;

                // Harmonic Excitation (Saturation)
                // x / (1 + |x|) soft clipper
                let sat_amount = amt * 2.5;
                let saturated = x * (1.0 + sat_amount) / (1.0 + sat_amount * x.abs());

                // Hard clipper to absolutely prevent exceeding 1.0 (anti-clipping)
                let y = (x * (1.0 - amt) + saturated * amt).clamp(-0.99, 0.99);

                *s = y;
            }
        }
        outputs.set_out(audio_buf, pool);
    }

    /// Resets the internal transient shaper and RMS envelope while preserving parameters.
    pub const fn reset_impl(&mut self) {
        self.transient_shaper.reset_impl();
        self.rms_env = 0.0;
        self.smoother_initialized = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode};

    const SAMPLE_RATE: f64 = 44100.0;
    const FRAMES: usize = 256;

    #[test]
    fn test_era_match_produces_finite_output() {
        // The era match node should produce finite, non-NaN output for a sine wave.
        let mut node = DjEraMatchNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        for _ in 0..10 {
            let in_buf =
                crate::test_utils::sine_buffer_with(&mut pool, 440.0, 0.5, FRAMES, 1, SAMPLE_RATE);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.5),
            ]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        let in_buf =
            crate::test_utils::sine_buffer_with(&mut pool, 440.0, 0.5, FRAMES, 1, SAMPLE_RATE);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        assert!(
            out_buf.as_raw().iter().all(|s| s.is_finite()),
            "All output samples should be finite"
        );
        // Should have non-zero output
        let energy: f64 = out_buf.as_raw().iter().map(|&s| (s as f64).powi(2)).sum();
        assert!(
            energy > 0.01,
            "Should produce non-zero output, energy={energy}"
        );
    }

    #[test]
    fn test_era_match_silence_produces_near_silence() {
        let mut node = DjEraMatchNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let in_buf = pool.get_audio_buffer_zeroed(FRAMES, 1);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let max_abs = out_buf
            .as_raw()
            .iter()
            .fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(
            max_abs < 0.01,
            "Silence should produce near-silence, max_abs={max_abs}"
        );
    }

    #[test]
    fn test_era_match_output_bounded_below_one() {
        // The soft clipper + hard clipper should keep output below 0.99.
        let mut node = DjEraMatchNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Feed a loud signal with max amount
        for _ in 0..20 {
            let in_buf =
                crate::test_utils::sine_buffer_with(&mut pool, 440.0, 0.95, FRAMES, 1, SAMPLE_RATE);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(1.0), // max amount
            ]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        let in_buf =
            crate::test_utils::sine_buffer_with(&mut pool, 440.0, 0.95, FRAMES, 1, SAMPLE_RATE);
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let max_abs = out_buf
            .as_raw()
            .iter()
            .fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(
            max_abs <= 0.99,
            "Output should be bounded to ±0.99, max_abs={max_abs}"
        );
    }

    #[test]
    fn test_era_match_amount_zero_near_passthrough() {
        // With amount=0, the processing should be minimal (close to passthrough).
        let mut node = DjEraMatchNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Warm up
        for _ in 0..5 {
            let in_buf =
                crate::test_utils::sine_buffer_with(&mut pool, 440.0, 0.3, FRAMES, 1, SAMPLE_RATE);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(0.0),
            ]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        let in_buf =
            crate::test_utils::sine_buffer_with(&mut pool, 440.0, 0.3, FRAMES, 1, SAMPLE_RATE);
        let dry_copy: alloc::vec::Vec<f32> = in_buf.as_raw().to_vec();
        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.0),
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        // With amount=0 the effect is bypassed; output should be close to input.
        let diff_energy: f64 = dry_copy
            .iter()
            .zip(out_buf.as_raw().iter())
            .map(|(d, w)| (*d as f64 - *w as f64).powi(2))
            .sum();
        let in_energy: f64 = dry_copy.iter().map(|&s| (s as f64).powi(2)).sum();
        let ratio = diff_energy / in_energy.max(1e-12);

        assert!(
            ratio < 0.5,
            "Amount=0 should be near passthrough, energy ratio={ratio}"
        );
    }

    #[test]
    fn test_era_match_default_values() {
        let node = DjEraMatchNode::default();
        assert_eq!(node.amount, 0.5);
        assert_eq!(node.sample_rate, 44100.0);
        assert_eq!(node.rms_env, 0.0);
    }

    #[test]
    fn test_era_match_reset_clears_envelopes_and_restores_fresh_output() {
        const FREQ_HZ: f32 = 440.0;
        const AMP: f32 = 0.8;
        const TARGET_AMOUNT: f32 = 0.75;

        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let mut node = DjEraMatchNode::default();
        let dirty_in =
            crate::test_utils::sine_buffer_with(&mut pool, FREQ_HZ, AMP, FRAMES, 1, SAMPLE_RATE);
        let dirty_out = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(dirty_in),
                DataValue::Control(TARGET_AMOUNT),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        assert_ne!(dirty_out.len(), 0);
        assert!(node.rms_env > 0.0);
        assert!(node.transient_shaper.fast_env > 0.0);

        node.reset();

        assert!(node.rms_env.abs() < f32::EPSILON);
        assert!(node.transient_shaper.fast_env.abs() < f32::EPSILON);
        assert!(node.transient_shaper.slow_env.abs() < f32::EPSILON);
        assert!((node.amount - TARGET_AMOUNT).abs() < f32::EPSILON);

        let mut fresh = DjEraMatchNode::default();
        let in_reset =
            crate::test_utils::sine_buffer_with(&mut pool, FREQ_HZ, AMP, FRAMES, 1, SAMPLE_RATE);
        let in_fresh =
            crate::test_utils::sine_buffer_with(&mut pool, FREQ_HZ, AMP, FRAMES, 1, SAMPLE_RATE);

        let out_reset = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(in_reset),
                DataValue::Control(TARGET_AMOUNT),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let out_fresh = fresh.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(in_fresh),
                DataValue::Control(TARGET_AMOUNT),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );

        let Some(DataValue::Audio(buf_reset)) = out_reset.get(0) else {
            panic!("Expected audio output after reset");
        };
        let Some(DataValue::Audio(buf_fresh)) = out_fresh.get(0) else {
            panic!("Expected audio output from fresh node");
        };
        for (&a, &b) in buf_reset.as_raw().iter().zip(buf_fresh.as_raw().iter()) {
            assert!(
                (a - b).abs() < 1e-6,
                "DjEraMatch mismatch after reset: {a} vs {b}"
            );
        }
    }

    #[test]
    fn test_dj_era_match_and_master_bus_context_isolation() {
        let mut pool = AudioBufferPool::new();
        let outer_slice = [1.0_f32; FRAMES];
        let mut slices = crate::graph::context::EMPTY_PARAM_SLICES;
        slices[0] = Some(&outer_slice);

        let mut ctx_with_slices = crate::test_utils::make_context(1, SAMPLE_RATE);
        ctx_with_slices.param_slices = &slices;
        let ctx_clean = crate::test_utils::make_context(1, SAMPLE_RATE);

        let mut n1 = DjEraMatchNode::default();
        let mut n2 = DjEraMatchNode::default();
        let in1 =
            crate::test_utils::sine_buffer_with(&mut pool, 220.0, 0.5, FRAMES, 1, SAMPLE_RATE);
        let in2 =
            crate::test_utils::sine_buffer_with(&mut pool, 220.0, 0.5, FRAMES, 1, SAMPLE_RATE);
        let out1 = n1.process_buffer(
            DataBatch::new(alloc::vec![DataValue::Audio(in1), DataValue::Control(1.0)]),
            FRAMES,
            &mut pool,
            &ctx_with_slices,
        );
        let out2 = n2.process_buffer(
            DataBatch::new(alloc::vec![DataValue::Audio(in2), DataValue::Control(1.0)]),
            FRAMES,
            &mut pool,
            &ctx_clean,
        );
        assert_eq!(
            out1[0].as_audio().unwrap().as_raw(),
            out2[0].as_audio().unwrap().as_raw()
        );

        #[cfg(feature = "super-nodes")]
        {
            let mut mb = crate::modules::master_bus::MasterBusNode::default();
            let mut mb_ctx = crate::test_utils::make_context(2, SAMPLE_RATE);
            mb_ctx.subsystem_mask = crate::graph::RenderSubsystemMask::LIVE_ALL;
            let mb_in =
                crate::test_utils::sine_buffer_with(&mut pool, 440.0, 0.2, FRAMES, 2, SAMPLE_RATE);
            let mb_out = mb.process_buffer(
                DataBatch::new(alloc::vec![DataValue::Audio(mb_in)]),
                FRAMES,
                &mut pool,
                &mb_ctx,
            );
            assert_eq!(
                mb_out.len(),
                1,
                "MasterBusNode must only return port 0 (out)"
            );
        }
    }
}
