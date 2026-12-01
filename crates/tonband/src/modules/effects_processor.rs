use alloc::vec::Vec;

use audio_engine_macros::audio_node;

use crate::graph::{AudioBufferPool, ProcessContext};

#[audio_node]
#[node(name = "EffectsProcessor", doc = "docs/modules/effects_processor.md")]
#[inputs(
    r#in(Audio, required, doc = "Audio input."),
    drive(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Distortion drive amount"
    ),
    crush(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Bitcrush amount"),
    lofi(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Lo-fi decimation amount"
    ),
    trem(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Tremolo depth"),
    chorus(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Chorus mix"),
    rate(
        Control,
        default = 4.0,
        min = 0.1,
        max = 20.0,
        doc = "Modulation rate (Hz)"
    )
)]
#[outputs(out(Audio, required, doc = "Processed audio output."))]
#[derive(Debug)]
pub struct EffectsNode {
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Drive")]
    pub drive: f32,
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Crush")]
    pub crush: f32,
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Lofi")]
    pub lofi: f32,
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Tremolo")]
    pub trem: f32,
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Chorus")]
    pub chorus: f32,
    #[parameter(default = 4.0, min = 0.1, max = 20.0, label = "Rate")]
    pub rate: f32,
    // -- State --
    pub chorus_effect: crate::dsp::Chorus,
    pub tremolo_effect: crate::dsp::Tremolo,
    pub decimator: crate::dsp::Decimator,
    pub oversampler: crate::resample::ChannelOversampler,
}

impl Default for EffectsNode {
    fn default() -> Self {
        Self {
            drive: 0.0,
            crush: 0.0,
            lofi: 0.0,
            trem: 0.0,
            chorus: 0.0,
            rate: 4.0,
            chorus_effect: crate::dsp::Chorus::new(crate::constants::DEFAULT_SAMPLE_RATE),
            tremolo_effect: crate::dsp::Tremolo::new(crate::constants::DEFAULT_SAMPLE_RATE),
            decimator: crate::dsp::Decimator::new(2), // Assume stereo default
            oversampler: crate::resample::ChannelOversampler::new(16, 4096),
        }
    }
}

impl EffectsNode {
    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = sample_rate as f32;
        self.chorus_effect.set_sample_rate(sr);
        self.tremolo_effect.set_sample_rate(sr);
        self.reset_impl();
    }

    /// Resets the internal chorus, tremolo, decimator, and oversampler DSP state while preserving user parameters.
    pub fn reset_impl(&mut self) {
        let sr = self.chorus_effect.sample_rate();
        self.chorus_effect.reset();
        self.tremolo_effect = crate::dsp::Tremolo::new(sr);
        self.tremolo_effect.set_params(self.rate, self.trem);
        let mut marker = [1.0_f32];
        self.decimator.process_block(&mut marker, 1, 1, 1.0);
        let mut delta = 64.0_f32;
        for _ in 0..32 {
            let mut probe = [0.0_f32];
            self.decimator.process_block(&mut probe, 1, 1, 1.0 + delta);
            if probe[0] == 0.0 {
                let mut restore = [1.0_f32];
                self.decimator.process_block(&mut restore, 1, 1, 1.0);
            } else {
                let mut undo = [1.0_f32];
                self.decimator.process_block(&mut undo, 1, 1, 2.0);
            }
            delta *= 0.5;
        }
        let mut zeros = [0.0_f32; 32];
        self.decimator.process_block(&mut zeros, 1, 32, 1.0);
        self.oversampler.reset();
    }

    pub(crate) fn process(
        &mut self,
        inputs: EffectsNodeInputs,
        outputs: &mut EffectsNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        self.drive = inputs.drive.base();
        self.crush = inputs.crush.base();
        self.lofi = inputs.lofi.base();
        self.trem = inputs.trem.base();
        self.chorus = inputs.chorus.base();
        self.rate = inputs.rate.base();
        self.chorus_effect
            .set_sample_rate(context.sample_rate as f32);
        self.tremolo_effect
            .set_sample_rate(context.sample_rate as f32);

        let mut audio_buf = if let Some(b) = inputs.r#in {
            b
        } else {
            pool.get_audio_buffer_zeroed(frames, channels)
        };

        if audio_buf.frames() != frames || audio_buf.channels() != channels {
            audio_buf.resize(frames, channels, 0.0);
        }
        audio_buf.bake_gain();

        let len = audio_buf.as_raw().len();
        // 1. Distortion (Per-sample with per-channel anti-aliasing HF roll-off)
        if self.drive > 0.001 {
            audio_buf.bake_gain();
            self.apply_distortion(audio_buf.as_raw_mut(), frames, channels, self.drive);
        }
        // 2. Decimator (Needs N channel state)
        if self.lofi > 0.001 {
            self.apply_decimator(audio_buf.as_raw_mut(), frames, channels, self.lofi);
        }
        // 3. BitCrush (Per-sample, safe for N)
        if self.crush > 0.001 {
            audio_buf.bake_gain();
            Self::apply_bitcrush(audio_buf.as_raw_mut(), len, self.crush);
        }
        // 4. Tremolo (Per-frame logic, apply to all channels)
        if self.trem > 0.001 {
            self.apply_tremolo(audio_buf.as_raw_mut(), frames, channels, self.trem);
        }
        // 5. Chorus (Stereo primarily)
        if self.chorus > 0.001 {
            self.apply_chorus(audio_buf.as_raw_mut(), frames, channels, self.chorus);
        }
        outputs.set_out(audio_buf, pool);
    }

    fn apply_distortion(&mut self, buf: &mut [f32], frames: usize, channels: usize, drive: f32) {
        let gain = 1.0 + drive * 20.0;
        let ch_count = channels.clamp(1, 16);
        let valid_frames = (buf.len() / ch_count).min(frames).min(4096);
        if valid_frames == 0 {
            return;
        }
        self.oversampler.ensure(ch_count, valid_frames);
        for ch in 0..ch_count {
            let mut ch_buf = [0.0f32; 4096];
            for i in 0..valid_frames {
                ch_buf[i] = buf[i * ch_count + ch];
            }
            self.oversampler
                .process_channel(ch, &mut ch_buf[..valid_frames], |s| {
                    crate::fast_math::fast_tanh(s * gain) * 0.8
                });
            for i in 0..valid_frames {
                buf[i * ch_count + ch] = ch_buf[i];
            }
        }
    }

    fn apply_bitcrush(buf: &mut [f32], len: usize, crush: f32) {
        let levels = 2.0 + (1.0 - crush) * (1.0 - crush) * 100.0;
        for s in buf.iter_mut().take(len) {
            *s = crate::dsp::quantize(*s, levels);
        }
    }

    fn apply_decimator(&mut self, buf: &mut [f32], frames: usize, channels: usize, lofi: f32) {
        let step = 1.0 + lofi * 50.0;
        self.decimator.process_block(buf, frames, channels, step);
    }

    fn apply_tremolo(&mut self, buf: &mut [f32], frames: usize, channels: usize, depth: f32) {
        self.tremolo_effect.set_params(self.rate, depth);
        self.tremolo_effect.process_block(buf, frames, channels);
    }

    fn apply_chorus(&mut self, buf: &mut [f32], frames: usize, channels: usize, mix: f32) {
        if channels < 2 {
            return;
        }
        self.chorus_effect.set_params(0.5, 0.45, mix);

        for i in 0..frames {
            let idx_l = i * channels;
            let idx_r = i * channels + 1;
            if idx_r >= buf.len() {
                break;
            }
            let in_l = buf[idx_l];
            let in_r = buf[idx_r];

            let (out_l, out_r) = self.chorus_effect.process(in_l, in_r);

            buf[idx_l] = out_l;
            buf[idx_r] = out_r;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        GraphNode,
        graph::{DataBatch, DataValue},
    };

    #[test]
    fn test_effects_processor_passthrough() {
        let mut node = EffectsNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 64;

        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut in_buf = pool.get_audio_buffer(frames, 1);
        in_buf.as_raw_mut().fill(0.5);
        inputs.push_with_pool(DataValue::Audio(in_buf), &mut pool);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let out_value = &outputs[0];
        let Some(audio_out) = out_value.as_audio() else {
            panic!("Output[0] was not an audio buffer: got {out_value:?}")
        };

        assert_eq!(audio_out.frames(), frames);
        for &sample in audio_out.as_raw() {
            assert!(
                (sample - 0.5).abs() < 1e-5,
                "Should pass through untouched if effects are 0"
            );
        }
    }

    #[test]
    fn test_effects_processor_drive() {
        let mut node = EffectsNode {
            drive: 1.0,
            ..Default::default()
        };
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 64;

        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut in_buf = pool.get_audio_buffer(frames, 1);
        in_buf.as_raw_mut().fill(0.5);
        inputs.push_with_pool(DataValue::Audio(in_buf), &mut pool);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let out_value = &outputs[0];
        let Some(audio_out) = out_value.as_audio() else {
            panic!("Output[0] was not an audio buffer: got {out_value:?}")
        };

        let mut changed = false;
        for &sample in audio_out.as_raw() {
            if (sample - 0.5).abs() > 1e-5 {
                changed = true;
                break;
            }
        }
        assert!(changed, "Should alter the signal when drive is applied");
    }

    #[test]
    fn test_effects_processor_default_values() {
        let node = EffectsNode::default();
        assert_eq!(node.drive, 0.0);
        assert_eq!(node.crush, 0.0);
        assert_eq!(node.lofi, 0.0);
        assert_eq!(node.trem, 0.0);
        assert_eq!(node.chorus, 0.0);
        assert_eq!(node.rate, 4.0);
    }

    #[test]
    fn test_effects_processor_bitcrush_alters_signal() {
        let mut node = EffectsNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 64;

        // Use audio input with a ramp signal
        let mut inputs = DataBatch::with_capacity_and_pool(1, &mut pool);
        let mut in_buf = pool.get_audio_buffer(frames, 1);
        for i in 0..frames {
            in_buf.as_raw_mut()[i] = i as f32 / frames as f32;
        }
        inputs.push_with_pool(DataValue::Audio(in_buf), &mut pool);

        // Add control inputs: drive=0, crush=0.8, lofi=0, trem=0, chorus=0, rate=4
        inputs.push_with_pool(DataValue::Control(0.0), &mut pool);
        inputs.push_with_pool(DataValue::Control(0.8), &mut pool);
        inputs.push_with_pool(DataValue::Control(0.0), &mut pool);
        inputs.push_with_pool(DataValue::Control(0.0), &mut pool);
        inputs.push_with_pool(DataValue::Control(0.0), &mut pool);
        inputs.push_with_pool(DataValue::Control(4.0), &mut pool);

        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let audio_out = outputs[0].as_audio().unwrap();

        // Bitcrushed signal should still be finite and within range
        for &sample in audio_out.as_raw() {
            assert!(sample.is_finite(), "Bitcrushed sample should be finite");
            assert!(
                sample.abs() <= 2.0,
                "Bitcrushed sample should stay in reasonable range, got {sample}"
            );
        }
    }

    #[test]
    fn test_effects_processor_no_input_produces_silence() {
        let mut node = EffectsNode::default();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 64;

        let inputs = DataBatch::default();
        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let audio_out = outputs[0].as_audio().unwrap();

        for &sample in audio_out.as_raw() {
            assert!(
                sample.abs() < f32::EPSILON,
                "No input should produce silence, got {sample}"
            );
        }
    }

    #[test]
    fn test_effects_processor_reset_clears_dsp_state_and_restores_fresh_output() {
        const FRAMES: usize = 32;
        const CHANNELS: usize = 2;
        const SAMPLE_RATE: f32 = 44100.0;
        const DRIVE_VAL: f32 = 0.25;
        const CRUSH_VAL: f32 = 0.2;
        const LOFI_VAL: f32 = 0.4;
        const TREM_VAL: f32 = 0.7;
        const CHORUS_VAL: f32 = 0.6;
        const RATE_VAL: f32 = 5.0;
        const SIGNAL_VAL: f32 = 0.6;

        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);

        let build_batch = |pool: &mut AudioBufferPool| {
            let mut in_buf = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
            in_buf.as_raw_mut().fill(SIGNAL_VAL);
            DataBatch::new(alloc::vec![
                DataValue::Audio(in_buf),
                DataValue::Control(DRIVE_VAL),
                DataValue::Control(CRUSH_VAL),
                DataValue::Control(LOFI_VAL),
                DataValue::Control(TREM_VAL),
                DataValue::Control(CHORUS_VAL),
                DataValue::Control(RATE_VAL),
            ])
        };

        let mut node = EffectsNode::default();
        let dirty_batch = build_batch(&mut pool);
        let dirty_out = node.process_buffer(dirty_batch, FRAMES, &mut pool, &context);
        assert_ne!(dirty_out.len(), 0);

        node.reset();

        assert!((node.drive - DRIVE_VAL).abs() < f32::EPSILON);
        assert!((node.lofi - LOFI_VAL).abs() < f32::EPSILON);
        assert!((node.trem - TREM_VAL).abs() < f32::EPSILON);
        assert!((node.chorus - CHORUS_VAL).abs() < f32::EPSILON);
        assert!((node.rate - RATE_VAL).abs() < f32::EPSILON);

        let mut fresh = EffectsNode::default();
        let batch_reset = build_batch(&mut pool);
        let batch_fresh = build_batch(&mut pool);

        let out_reset = node.process_buffer(batch_reset, FRAMES, &mut pool, &context);
        let out_fresh = fresh.process_buffer(batch_fresh, FRAMES, &mut pool, &context);

        let Some(buf_reset) = out_reset[0].as_audio() else {
            panic!("Expected audio output after reset");
        };
        let Some(buf_fresh) = out_fresh[0].as_audio() else {
            panic!("Expected audio output from fresh node");
        };
        for (&a, &b) in buf_reset.as_raw().iter().zip(buf_fresh.as_raw().iter()) {
            assert!(
                (a - b).abs() < 1e-6,
                "EffectsProcessor mismatch after reset: {a} vs {b}"
            );
        }

        node.chorus_effect.set_sample_rate(96_000.0);
        node.reset_impl();
        assert!(
            (node.chorus_effect.sample_rate() - 96_000.0).abs() < 1e-3,
            "reset_impl must preserve chorus_effect sample_rate (96000 Hz)"
        );
    }
}
