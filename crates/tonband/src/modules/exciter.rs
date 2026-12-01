//! High-frequency harmonic exciter ("Aural Exciter" / air enhancer).
//!
//! Splits the signal above `freq` using a 2nd-order Zero-Delay-Feedback TPT SVF high-pass,
//! generates even and odd upper harmonics via asymmetric soft waveshaping with DC blocking,
//! and mixes the synthesized high-frequency sparkle back into the dry signal.

use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    fast_math::FastMathExt,
    graph::{AudioBufferExt, ProcessContext, parameter::GraphParameterSmoother},
    resample::ChannelOversampler,
};

/// Default high-pass split frequency (Hz) for harmonic generation.
pub const EXCITER_DEFAULT_FREQ_HZ: f32 = 3200.0;
/// Default harmonic drive amount (`0.0..1.0`).
pub const EXCITER_DEFAULT_DRIVE: f32 = 0.32;
/// Default wet/dry mix (`0.0..1.0`).
pub const EXCITER_DEFAULT_MIX: f32 = 0.24;
/// Latency in samples introduced by the 2× polyphase IIR oversampler.
pub const EXCITER_LATENCY_SAMPLES: u32 = 2;

/// Unity-slope asymmetric harmonic waveshaper with zero DC offset at zero input.
///
/// Small-signal derivative at `x = 0` is `1.0` for all `drive` in `[0.0, 1.0]`, while
/// higher `drive` synthesizes rich even (`x^2`) and odd (`tanh`) upper harmonics without
/// inflating linear high-frequency gain.
#[inline]
#[must_use]
pub fn saturate_harmonic(x: f32, drive: f32) -> f32 {
    let d = drive.clamp(0.0, 1.0);
    let gain = 1.0 + d * 6.0;
    let asym = 0.25 * d * x * x * gain;
    ((x * gain + asym).fast_tanh() - asym.fast_tanh()) / gain
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ChannelExciterFilter {
    ic1eq: f32,
    ic2eq: f32,
    dc_prev_in: f32,
    dc_prev_out: f32,
    dry_delay: [f32; 2],
}

impl ChannelExciterFilter {
    #[inline]
    pub fn step_split_and_delay_dry(&mut self, input: f32, g: f32, k: f32) -> (f32, f32) {
        let x = if input.is_finite() { input } else { 0.0 };
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;

        let v3 = x - self.ic2eq;
        let v1 = a1 * self.ic1eq + a2 * v3;
        let v2 = self.ic2eq + a2 * self.ic1eq + a3 * v3;

        let next_ic1 = 2.0 * v1 - self.ic1eq;
        let next_ic2 = 2.0 * v2 - self.ic2eq;
        if !next_ic1.is_finite() || !next_ic2.is_finite() || !v1.is_finite() || !v2.is_finite() {
            self.ic1eq = 0.0;
            self.ic2eq = 0.0;
            self.dry_delay = [0.0; 2];
            return (0.0, 0.0);
        }
        self.ic1eq = next_ic1;
        self.ic2eq = next_ic2;

        let hp = x - k * v1 - v2;
        let hf_dry = x - v2;
        let dry_aligned = v2 + self.dry_delay[0];
        self.dry_delay[0] = self.dry_delay[1];
        self.dry_delay[1] = if hf_dry.is_finite() { hf_dry } else { 0.0 };
        let hp_safe = if hp.is_finite() { hp } else { 0.0 };
        let dry_safe = if dry_aligned.is_finite() {
            dry_aligned
        } else {
            0.0
        };
        (hp_safe, dry_safe)
    }

    #[inline]
    pub fn step_dc_block(&mut self, shaped: f32) -> f32 {
        let s = if shaped.is_finite() { shaped } else { 0.0 };
        let dc_out = s - self.dc_prev_in + 0.990 * self.dc_prev_out;
        if !dc_out.is_finite() {
            self.dc_prev_in = 0.0;
            self.dc_prev_out = 0.0;
            return 0.0;
        }
        self.dc_prev_in = s;
        self.dc_prev_out = dc_out;
        dc_out
    }

    #[inline]
    pub fn process_sample(&mut self, input: f32, g: f32, k: f32, drive: f32) -> f32 {
        let (hp, _) = self.step_split_and_delay_dry(input, g, k);
        let shaped = saturate_harmonic(hp, drive);
        self.step_dc_block(shaped)
    }
}

/// Studio high-frequency harmonic exciter node.
#[audio_node]
#[node(name = "Exciter", doc = "docs/modules/eq.md")]
#[inputs(
    r#in(Audio, required, doc = "Audio In"),
    freq(
        Control,
        default = 3200.0,
        min = 800.0,
        max = 12000.0,
        unit = "Hz",
        label = "Freq",
        doc = "High-pass split frequency (Hz)"
    ),
    drive(
        Control,
        default = 0.32,
        min = 0.0,
        max = 1.0,
        label = "Drive",
        doc = "Harmonic saturation drive"
    ),
    mix(
        Control,
        default = 0.24,
        min = 0.0,
        max = 1.0,
        label = "Mix",
        doc = "Wet/dry harmonic blend"
    ),
    bypass(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Bypass exciter")
)]
#[outputs(out(Audio, required, doc = "Audio Out"))]
#[derive(Debug)]
pub struct ExciterNode {
    pub freq: f32,
    pub drive: f32,
    pub mix: f32,
    pub bypass: f32,
    pub filters: Vec<ChannelExciterFilter>,
    pub oversampler: ChannelOversampler,
    pub freq_smoother: GraphParameterSmoother,
    pub drive_smoother: GraphParameterSmoother,
    pub mix_smoother: GraphParameterSmoother,
    pub smoother_initialized: bool,
}

impl Default for ExciterNode {
    fn default() -> Self {
        Self {
            freq: EXCITER_DEFAULT_FREQ_HZ,
            drive: EXCITER_DEFAULT_DRIVE,
            mix: EXCITER_DEFAULT_MIX,
            bypass: 0.0,
            filters: vec![ChannelExciterFilter::default(); 2],
            oversampler: ChannelOversampler::new(12, 512),
            freq_smoother: GraphParameterSmoother::new(EXCITER_DEFAULT_FREQ_HZ),
            drive_smoother: GraphParameterSmoother::new(EXCITER_DEFAULT_DRIVE),
            mix_smoother: GraphParameterSmoother::new(EXCITER_DEFAULT_MIX),
            smoother_initialized: false,
        }
    }
}

impl ExciterNode {
    pub fn activate_impl(&mut self, _sample_rate: f64, max_frames: usize) {
        let max_channels = 8;
        if self.filters.len() < max_channels {
            self.filters
                .resize(max_channels, ChannelExciterFilter::default());
        }
        self.oversampler.ensure(max_channels, max_frames.max(1));
    }
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub fn reset_impl(&mut self) {
        for f in &mut self.filters {
            *f = ChannelExciterFilter::default();
        }
        self.oversampler.reset();
        self.freq_smoother.reset(self.freq);
        self.drive_smoother.reset(self.drive);
        self.mix_smoother.reset(self.mix);
        self.smoother_initialized = false;
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        EXCITER_LATENCY_SAMPLES
    }

    #[inline]
    fn process_channel_sample(
        &mut self,
        ch: usize,
        s: f32,
        g: f32,
        k: f32,
        drive: f32,
        mix: f32,
    ) -> f32 {
        let clean_s = if s.is_finite() { s } else { 0.0 };
        let (hp, dry_aligned) = self.filters[ch].step_split_and_delay_dry(clean_s, g, k);
        let mut os_sample = [hp];
        self.oversampler
            .process_channel(ch, &mut os_sample, |x| saturate_harmonic(x, drive));
        if !os_sample[0].is_finite() {
            self.oversampler.reset();
            os_sample[0] = 0.0;
        }
        let exc = self.filters[ch].step_dc_block(os_sample[0]);
        let out = dry_aligned + exc * mix;
        if out.is_finite() { out } else { 0.0 }
    }

    /// Processes an interleaved buffer in place (used by `MasterBusNode` right after EQ).
    pub fn process_interleaved_in_place(
        &mut self,
        raw: &mut [f32],
        channels: usize,
        frames: usize,
        sample_rate: f32,
    ) {
        let mix = self.mix.clamp(0.0, 1.0);
        if mix <= 0.0 || self.bypass > 0.5 || channels == 0 {
            return;
        }
        if self.filters.len() < channels {
            self.filters
                .resize(channels, ChannelExciterFilter::default());
        }
        self.oversampler.ensure(channels, 1);
        let sr = sample_rate.max(8000.0);
        let cutoff = self.freq.clamp(800.0, (sr * 0.45).min(12000.0));
        let g = crate::fast_math::fast_tan_for_filter_f64(f64::from(cutoff), 1.0 / f64::from(sr))
            as f32;
        let k = core::f32::consts::SQRT_2;
        let drive = self.drive.clamp(0.0, 1.0);

        for i in 0..frames {
            for ch in 0..channels {
                let idx = i * channels + ch;
                if idx < raw.len() {
                    let s = raw[idx];
                    raw[idx] = self.process_channel_sample(ch, s, g, k, drive, mix);
                }
            }
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: ExciterNodeInputs,
        outputs: &mut ExciterNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);

        if self.filters.len() < channels {
            self.filters
                .resize(channels, ChannelExciterFilter::default());
        }
        self.oversampler.ensure(channels, 1);

        self.freq = inputs.freq.base();
        self.drive = inputs.drive.base();
        self.mix = inputs.mix.base();
        self.bypass = inputs.bypass.base();

        let mut audio_in = inputs.r#in.unwrap_or_zeroed(frames, channels, pool);
        if self.bypass > 0.5 || self.mix <= 0.0 {
            for s in audio_in.as_raw_mut() {
                if !s.is_finite() {
                    *s = 0.0;
                }
            }
            outputs.set_out(audio_in, pool);
            return;
        }

        let sr = sample_rate.max(8000.0);
        self.freq_smoother.set_sample_rate(sr);
        self.drive_smoother.set_sample_rate(sr);
        self.mix_smoother.set_sample_rate(sr);
        if !self.smoother_initialized {
            self.freq_smoother.reset(self.freq);
            self.drive_smoother.reset(self.drive);
            self.mix_smoother.reset(self.mix);
            self.smoother_initialized = true;
        }
        self.freq_smoother.set_target(self.freq);
        self.drive_smoother.set_target(self.drive);
        self.mix_smoother.set_target(self.mix);

        let k = core::f32::consts::SQRT_2;
        let max_fc = (sr * 0.45).min(12000.0);
        let inv_sr = 1.0 / f64::from(sr);
        let settled = self.freq_smoother.is_settled()
            && self.drive_smoother.is_settled()
            && self.mix_smoother.is_settled();

        let raw = audio_in.as_raw_mut();
        if settled {
            self.freq_smoother.advance_n(frames);
            self.drive_smoother.advance_n(frames);
            self.mix_smoother.advance_n(frames);
            let cutoff = self.freq_smoother.current_value.clamp(800.0, max_fc);
            let g = crate::fast_math::fast_tan_for_filter_f64(f64::from(cutoff), inv_sr) as f32;
            let drive = self.drive_smoother.current_value.clamp(0.0, 1.0);
            let mix = self.mix_smoother.current_value.clamp(0.0, 1.0);

            for i in 0..frames {
                for ch in 0..channels {
                    let idx = i * channels + ch;
                    if idx < raw.len() {
                        let s = raw[idx];
                        raw[idx] = self.process_channel_sample(ch, s, g, k, drive, mix);
                    }
                }
            }
        } else {
            let mut last_fc = -1.0_f32;
            let mut g = 0.0_f32;
            for i in 0..frames {
                let cutoff = self.freq_smoother.next_value().clamp(800.0, max_fc);
                if (cutoff - last_fc).abs() > 0.5 {
                    last_fc = cutoff;
                    g = crate::fast_math::fast_tan_for_filter_f64(f64::from(cutoff), inv_sr) as f32;
                }
                let drive = self.drive_smoother.next_value().clamp(0.0, 1.0);
                let mix = self.mix_smoother.next_value().clamp(0.0, 1.0);
                for ch in 0..channels {
                    let idx = i * channels + ch;
                    if idx < raw.len() {
                        let s = raw[idx];
                        raw[idx] = self.process_channel_sample(ch, s, g, k, drive, mix);
                    }
                }
            }
        }
        outputs.set_out(audio_in, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_exciter_adds_high_frequency_harmonics_without_dc() {
        let mut exciter = ExciterNode {
            freq: 2500.0,
            drive: 0.6,
            mix: 0.5,
            ..Default::default()
        };

        let sr = 48_000.0;
        let mut dry_energy = 0.0f32;
        let mut wet_energy = 0.0f32;
        let mut sum_dc = 0.0f32;

        for i in 0..2048 {
            let t = i as f32 / sr;
            let s = (2.0 * core::f32::consts::PI * 3000.0 * t).sin() * 0.4;
            let mut frame = [s, s];
            exciter.process_interleaved_in_place(&mut frame, 2, 1, sr);
            if i > 256 {
                dry_energy += s * s;
                wet_energy += frame[0] * frame[0];
                sum_dc += frame[0];
            }
        }

        assert!(
            wet_energy > dry_energy * 1.05,
            "Exciter should synthesize additional high-frequency harmonic energy"
        );
        let mean_dc = (sum_dc / 1792.0).abs();
        assert!(
            mean_dc < 1e-3,
            "Exciter DC blocker should keep DC offset minimal, got {mean_dc}"
        );
    }
}
