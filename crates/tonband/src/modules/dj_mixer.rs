use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::{
    dsp::ParameterSmoother,
    graph::{AudioBufferPool, ProcessContext},
};

#[repr(u8)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    Default,
    audio_engine_macros::ParamEnum,
)]
pub enum CrossfaderCurve {
    #[default]
    #[param_enum(tag = "linear", aliases = ["lin", "blend"])]
    Linear = 0,
    #[param_enum(tag = "constant_power", aliases = ["equal_power", "power", "smooth"])]
    ConstantPower = 1,
    #[param_enum(tag = "cut", aliases = ["scratch", "sharp", "fast_cut"])]
    Cut = 2,
}

impl CrossfaderCurve {
    #[must_use]
    pub fn from_f32(val: f32) -> Self {
        Self::from_param(val)
    }
}

#[audio_node]
#[node(name = "DJ Mixer", doc = "docs/modules/dj_mixer.md")]
#[inputs(
    deck_a(Audio, doc = "Deck A Audio In"),
    deck_b(Audio, doc = "Deck B Audio In"),
    crossfader(
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Crossfader Position (0.0 = A, 1.0 = B)"
    ),
    curve(
        Control,
        enum_type = CrossfaderCurve,
        default = 0.0,
        doc = "Curve (0=Linear, 1=ConstantPower, 2=Cut)"
    ),
    master_volume(
        Control,
        default = 1.0,
        min = 0.0,
        max = 2.0,
        label = "Master Volume",
        doc = "Master output volume (0.0 = silence, 1.0 = unity, 2.0 = +6dB)"
    )
)]
#[outputs(out(Audio, required, doc = "Master Mix Out"))]
#[derive(Debug)]
pub struct DjMixerNode {
    /// Current crossfader position.
    pub crossfader: f32,
    /// Current curve type selector.
    pub curve: f32,
    /// Current master volume.
    pub master_volume: f32,
    /// Smoother for crossfader to prevent zipper noise.
    pub crossfader_smoother: ParameterSmoother,
    /// Smoother for master volume to prevent zipper noise.
    pub master_volume_smoother: ParameterSmoother,
    /// Last sample rate used to compute smoother time constants.
    last_sample_rate: f32,
}

/// Declared `crossfader` default: both decks equally loud.
const CENTRE_CROSSFADER: f32 = 0.5;
/// Declared `master_volume` default: unity gain.
const UNITY_MASTER_VOLUME: f32 = 1.0;
/// Smoothing time constant shared by the DJ crossfader, master, and stem gain smoothers (10 ms).
const MIXER_SMOOTHING_SECONDS: f32 = 0.01;
/// Sample-rate delta threshold (Hz) triggering smoother retuning.
const SAMPLE_RATE_EPSILON_HZ: f32 = 0.5;

impl Default for DjMixerNode {
    fn default() -> Self {
        let default_sr = f64::from(crate::constants::DEFAULT_SAMPLE_RATE);
        Self {
            crossfader: CENTRE_CROSSFADER,
            curve: 0.0,
            master_volume: UNITY_MASTER_VOLUME,
            crossfader_smoother: ParameterSmoother::new_with_time_constant(
                CENTRE_CROSSFADER,
                MIXER_SMOOTHING_SECONDS,
                default_sr,
            ),
            master_volume_smoother: ParameterSmoother::new_with_time_constant(
                UNITY_MASTER_VOLUME,
                MIXER_SMOOTHING_SECONDS,
                default_sr,
            ),
            last_sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
        }
    }
}

impl DjMixerNode {
    /// Retunes crossfader and master volume smoothers for `sample_rate`.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr_f32 = crate::fast_math::sample_rate_f32(sample_rate);
        self.last_sample_rate = sr_f32;
        self.crossfader_smoother
            .set_alpha_from_time_constant(MIXER_SMOOTHING_SECONDS, f64::from(sr_f32));
        self.master_volume_smoother
            .set_alpha_from_time_constant(MIXER_SMOOTHING_SECONDS, f64::from(sr_f32));
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}
    pub(crate) fn process(
        &mut self,
        inputs: DjMixerNodeInputs,
        outputs: &mut DjMixerNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let channels = context.channels;
        let sr_f32 = crate::fast_math::sample_rate_f32(context.sample_rate);
        if (sr_f32 - self.last_sample_rate).abs() > SAMPLE_RATE_EPSILON_HZ {
            self.activate_impl(f64::from(sr_f32), frames);
        }

        let mut out_buffer = pool.get_audio_buffer_zeroed(frames, channels);
        let out_raw = out_buffer.as_raw_mut();

        let a_raw = inputs
            .deck_a
            .as_ref()
            .map(super::super::graph::buffers::audio_buffer::AudioBuffer::as_raw);
        let a_ch = inputs.deck_a.as_ref().map_or(1, |b| b.channels().max(1));
        let b_raw = inputs
            .deck_b
            .as_ref()
            .map(super::super::graph::buffers::audio_buffer::AudioBuffer::as_raw);
        let b_ch = inputs.deck_b.as_ref().map_or(1, |b| b.channels().max(1));

        self.crossfader = inputs.crossfader.base();
        self.curve = inputs.curve.base();
        self.master_volume = inputs.master_volume.base();
        let base_curve = self.curve_enum();

        for i in 0..frames {
            self.crossfader_smoother
                .set_target(inputs.crossfader.at(i).clamp(0.0, 1.0));
            self.master_volume_smoother
                .set_target(inputs.master_volume.at(i));

            let pos = self.crossfader_smoother.process();
            let curve_type = if inputs.curve.is_constant() {
                base_curve
            } else {
                CrossfaderCurve::from_param(inputs.curve.at(i))
            };

            let (gain_a, gain_b) = match curve_type {
                CrossfaderCurve::Linear => {
                    // Linear: A goes from 1 to 0, B goes from 0 to 1
                    (1.0 - pos, pos)
                }
                CrossfaderCurve::ConstantPower => {
                    // Constant power: sin/cos mapping
                    let angle = pos * core::f32::consts::PI / 2.0;
                    (
                        crate::fast_math::fast_cos(angle),
                        crate::fast_math::fast_sin(angle),
                    )
                }
                CrossfaderCurve::Cut => {
                    // Cut/Scratch: sharp cut-in at edges
                    // We'll use a 5% cut-in zone.
                    let cut_point = 0.05;
                    let ga = if pos > 1.0 - cut_point {
                        (1.0 - pos) / cut_point
                    } else {
                        1.0
                    };
                    let gb = if pos < cut_point {
                        pos / cut_point
                    } else {
                        1.0
                    };
                    (ga, gb)
                }
            };

            let vol = self.master_volume_smoother.process();

            for ch in 0..channels {
                let idx = i * channels + ch;

                let val_a = a_raw.map_or(0.0, |raw| {
                    raw.get(i * a_ch + ch.min(a_ch - 1)).copied().unwrap_or(0.0)
                });
                let val_b = b_raw.map_or(0.0, |raw| {
                    raw.get(i * b_ch + ch.min(b_ch - 1)).copied().unwrap_or(0.0)
                });

                out_raw[idx] = (val_a * gain_a + val_b * gain_b) * vol;
            }
        }

        if let Some(buf) = inputs.deck_a {
            pool.return_audio_buffer(buf);
        }
        if let Some(buf) = inputs.deck_b {
            pool.return_audio_buffer(buf);
        }

        outputs.set_out(out_buffer, pool);
    }

    /// Resets the crossfader and master volume smoothers to their current parameter values.
    pub const fn reset_impl(&mut self) {
        self.crossfader_smoother.set_immediate(self.crossfader);
        self.master_volume_smoother
            .set_immediate(self.master_volume);
    }
}

#[audio_node]
#[node(name = "DJ Stem Mixer", doc = "docs/modules/dj_stem_mixer.md")]
#[inputs(
    vocals(Audio, doc = "Vocals In"),
    drums(Audio, doc = "Drums In"),
    bass(Audio, doc = "Bass In"),
    melody(Audio, doc = "Melody In"),
    gain_vocals(Control, default = 1.0, min = 0.0, max = 1.0, doc = "Vocals Gain"),
    gain_drums(Control, default = 1.0, min = 0.0, max = 1.0, doc = "Drums Gain"),
    gain_bass(Control, default = 1.0, min = 0.0, max = 1.0, doc = "Bass Gain"),
    gain_melody(Control, default = 1.0, min = 0.0, max = 1.0, doc = "Melody Gain")
)]
#[outputs(out(Audio, required, doc = "Mixed Stems Out"))]
#[derive(Debug)]
pub struct DjStemMixerNode {
    pub gain_vocals: f32,
    pub gain_drums: f32,
    pub gain_bass: f32,
    pub gain_melody: f32,
    /// Smoother for vocals gain.
    pub gain_vocals_smoother: ParameterSmoother,
    /// Smoother for drums gain.
    pub gain_drums_smoother: ParameterSmoother,
    /// Smoother for bass gain.
    pub gain_bass_smoother: ParameterSmoother,
    /// Smoother for melody gain.
    pub gain_melody_smoother: ParameterSmoother,
    /// Last sample rate used to compute stem smoother time constants.
    last_sample_rate: f32,
}

impl Default for DjStemMixerNode {
    fn default() -> Self {
        let default_sr = f64::from(crate::constants::DEFAULT_SAMPLE_RATE);
        Self {
            gain_vocals: UNITY_MASTER_VOLUME,
            gain_drums: UNITY_MASTER_VOLUME,
            gain_bass: UNITY_MASTER_VOLUME,
            gain_melody: UNITY_MASTER_VOLUME,
            gain_vocals_smoother: ParameterSmoother::new_with_time_constant(
                UNITY_MASTER_VOLUME,
                MIXER_SMOOTHING_SECONDS,
                default_sr,
            ),
            gain_drums_smoother: ParameterSmoother::new_with_time_constant(
                UNITY_MASTER_VOLUME,
                MIXER_SMOOTHING_SECONDS,
                default_sr,
            ),
            gain_bass_smoother: ParameterSmoother::new_with_time_constant(
                UNITY_MASTER_VOLUME,
                MIXER_SMOOTHING_SECONDS,
                default_sr,
            ),
            gain_melody_smoother: ParameterSmoother::new_with_time_constant(
                UNITY_MASTER_VOLUME,
                MIXER_SMOOTHING_SECONDS,
                default_sr,
            ),
            last_sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
        }
    }
}

impl DjStemMixerNode {
    /// Retunes all four stem gain smoothers for `sample_rate`.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr_f32 = crate::fast_math::sample_rate_f32(sample_rate);
        let sr = f64::from(sr_f32);
        self.last_sample_rate = sr_f32;
        self.gain_vocals_smoother
            .set_alpha_from_time_constant(MIXER_SMOOTHING_SECONDS, sr);
        self.gain_drums_smoother
            .set_alpha_from_time_constant(MIXER_SMOOTHING_SECONDS, sr);
        self.gain_bass_smoother
            .set_alpha_from_time_constant(MIXER_SMOOTHING_SECONDS, sr);
        self.gain_melody_smoother
            .set_alpha_from_time_constant(MIXER_SMOOTHING_SECONDS, sr);
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}
    pub(crate) fn process(
        &mut self,
        inputs: DjStemMixerNodeInputs,
        outputs: &mut DjStemMixerNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let channels = context.channels;
        let sr_f32 = crate::fast_math::sample_rate_f32(context.sample_rate);
        if (sr_f32 - self.last_sample_rate).abs() > SAMPLE_RATE_EPSILON_HZ {
            self.activate_impl(f64::from(sr_f32), frames);
        }
        self.gain_vocals = inputs.gain_vocals.base();
        self.gain_drums = inputs.gain_drums.base();
        self.gain_bass = inputs.gain_bass.base();
        self.gain_melody = inputs.gain_melody.base();

        let mut out_buffer = pool.get_audio_buffer_zeroed(frames, channels);
        let out_raw = out_buffer.as_raw_mut();

        let mut vocals = inputs.vocals;
        if let Some(b) = vocals.as_mut() {
            b.bake_gain();
        }
        let mut drums = inputs.drums;
        if let Some(b) = drums.as_mut() {
            b.bake_gain();
        }
        let mut bass = inputs.bass;
        if let Some(b) = bass.as_mut() {
            b.bake_gain();
        }
        let mut melody = inputs.melody;
        if let Some(b) = melody.as_mut() {
            b.bake_gain();
        }
        let voc_raw = vocals
            .as_ref()
            .map(super::super::graph::buffers::audio_buffer::AudioBuffer::as_raw);
        let voc_ch = vocals.as_ref().map_or(1, |b| b.channels().max(1));
        let dru_raw = drums
            .as_ref()
            .map(super::super::graph::buffers::audio_buffer::AudioBuffer::as_raw);
        let dru_ch = drums.as_ref().map_or(1, |b| b.channels().max(1));
        let bas_raw = bass
            .as_ref()
            .map(super::super::graph::buffers::audio_buffer::AudioBuffer::as_raw);
        let bas_ch = bass.as_ref().map_or(1, |b| b.channels().max(1));
        let mel_raw = melody
            .as_ref()
            .map(super::super::graph::buffers::audio_buffer::AudioBuffer::as_raw);
        let mel_ch = melody.as_ref().map_or(1, |b| b.channels().max(1));

        for i in 0..frames {
            self.gain_vocals_smoother
                .set_target(inputs.gain_vocals.at(i));
            self.gain_drums_smoother.set_target(inputs.gain_drums.at(i));
            self.gain_bass_smoother.set_target(inputs.gain_bass.at(i));
            self.gain_melody_smoother
                .set_target(inputs.gain_melody.at(i));

            let g_voc = self.gain_vocals_smoother.process();
            let g_dru = self.gain_drums_smoother.process();
            let g_bas = self.gain_bass_smoother.process();
            let g_mel = self.gain_melody_smoother.process();

            for ch in 0..channels {
                let idx = i * channels + ch;

                let v_voc = voc_raw.map_or(0.0, |raw| {
                    raw.get(i * voc_ch + ch.min(voc_ch - 1))
                        .copied()
                        .unwrap_or(0.0)
                });
                let v_dru = dru_raw.map_or(0.0, |raw| {
                    raw.get(i * dru_ch + ch.min(dru_ch - 1))
                        .copied()
                        .unwrap_or(0.0)
                });
                let v_bas = bas_raw.map_or(0.0, |raw| {
                    raw.get(i * bas_ch + ch.min(bas_ch - 1))
                        .copied()
                        .unwrap_or(0.0)
                });
                let v_mel = mel_raw.map_or(0.0, |raw| {
                    raw.get(i * mel_ch + ch.min(mel_ch - 1))
                        .copied()
                        .unwrap_or(0.0)
                });

                out_raw[idx] = v_voc * g_voc + v_dru * g_dru + v_bas * g_bas + v_mel * g_mel;
            }
        }

        if let Some(buf) = vocals {
            pool.return_audio_buffer(buf);
        }
        if let Some(buf) = drums {
            pool.return_audio_buffer(buf);
        }
        if let Some(buf) = bass {
            pool.return_audio_buffer(buf);
        }
        if let Some(buf) = melody {
            pool.return_audio_buffer(buf);
        }

        outputs.set_out(out_buffer, pool);
    }

    /// Resets all stem gain smoothers to their current parameter values.
    pub const fn reset_impl(&mut self) {
        self.gain_vocals_smoother.set_immediate(self.gain_vocals);
        self.gain_drums_smoother.set_immediate(self.gain_drums);
        self.gain_bass_smoother.set_immediate(self.gain_bass);
        self.gain_melody_smoother.set_immediate(self.gain_melody);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DataBatch, DataValue, graph::GraphNode};

    #[test]
    fn test_crossfader_curve_from_f32() {
        assert_eq!(CrossfaderCurve::from_f32(0.0), CrossfaderCurve::Linear);
        assert_eq!(CrossfaderCurve::from_f32(0.49), CrossfaderCurve::Linear);
        assert_eq!(
            CrossfaderCurve::from_f32(0.5),
            CrossfaderCurve::ConstantPower
        );
        assert_eq!(
            CrossfaderCurve::from_f32(1.0),
            CrossfaderCurve::ConstantPower
        );
        assert_eq!(CrossfaderCurve::from_f32(1.5), CrossfaderCurve::Cut);
        assert_eq!(CrossfaderCurve::from_f32(2.0), CrossfaderCurve::Cut);
    }

    #[test]
    fn test_crossfader_curve_default_is_linear() {
        assert_eq!(CrossfaderCurve::default(), CrossfaderCurve::Linear);
    }

    #[test]
    fn test_dj_mixer_default() {
        let mixer = DjMixerNode::default();
        assert_eq!(mixer.crossfader, CENTRE_CROSSFADER);
        assert_eq!(mixer.curve, 0.0);
        assert_eq!(mixer.master_volume, UNITY_MASTER_VOLUME);
    }

    #[test]
    fn test_dj_mixer_active_voices() {
        let mixer = DjMixerNode::default();
        assert_eq!(mixer.active_voices_impl(), 0);
    }

    #[test]
    fn test_dj_stem_mixer_default() {
        let mixer = DjStemMixerNode::default();
        assert_eq!(mixer.active_voices_impl(), 0);
        let mut mixer = DjStemMixerNode::default();
        assert!(mixer.poll_status_impl().is_none());
    }

    #[test]
    fn test_dj_mixer_reset_clears_smoothers_and_restores_fresh_output() {
        use crate::graph::{DataBatch, DataValue, GraphNode};

        const FRAMES: usize = 32;
        const CHANNELS: usize = 1;
        const DIRTY_CROSSFADER: f32 = 1.0;
        const DIRTY_VOLUME: f32 = 0.1;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: CHANNELS,
            ..ProcessContext::default()
        };

        let mut node = DjMixerNode::default();
        let mut dirty_a = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        dirty_a.as_raw_mut().fill(1.0);
        let mut dirty_b = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        dirty_b.as_raw_mut().fill(0.5);
        let dirty_out = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(dirty_a),
                DataValue::Audio(dirty_b),
                DataValue::Control(DIRTY_CROSSFADER),
                DataValue::Control(0.0),
                DataValue::Control(DIRTY_VOLUME),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        assert_ne!(dirty_out.len(), 0);
        assert!((node.crossfader_smoother.current - CENTRE_CROSSFADER).abs() > 0.01);

        node.crossfader = CENTRE_CROSSFADER;
        node.master_volume = UNITY_MASTER_VOLUME;
        node.reset();

        assert!((node.crossfader_smoother.current - CENTRE_CROSSFADER).abs() < f32::EPSILON);
        assert!((node.master_volume_smoother.current - UNITY_MASTER_VOLUME).abs() < f32::EPSILON);

        let mut fresh = DjMixerNode::default();
        let mut in_a_reset = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_a_reset.as_raw_mut().fill(1.0);
        let mut in_b_reset = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_b_reset.as_raw_mut().fill(0.5);
        let mut in_a_fresh = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_a_fresh.as_raw_mut().fill(1.0);
        let mut in_b_fresh = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        in_b_fresh.as_raw_mut().fill(0.5);

        let out_reset = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(in_a_reset),
                DataValue::Audio(in_b_reset),
                DataValue::Control(CENTRE_CROSSFADER),
                DataValue::Control(0.0),
                DataValue::Control(UNITY_MASTER_VOLUME),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let out_fresh = fresh.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(in_a_fresh),
                DataValue::Audio(in_b_fresh),
                DataValue::Control(CENTRE_CROSSFADER),
                DataValue::Control(0.0),
                DataValue::Control(UNITY_MASTER_VOLUME),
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
                "DjMixer mismatch after reset: {a} vs {b}"
            );
        }
    }

    #[test]
    fn test_dj_stem_mixer_reset_clears_smoothers_and_restores_fresh_output() {
        const FRAMES: usize = 32;
        const CHANNELS: usize = 1;
        const DIRTY_GAIN: f32 = 0.0;
        const UNITY_GAIN: f32 = 1.0;

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: CHANNELS,
            ..ProcessContext::default()
        };

        let mut node = DjStemMixerNode::default();
        let mut dirty_voc = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        dirty_voc.as_raw_mut().fill(1.0);
        let dirty_out = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(dirty_voc),
                DataValue::None,
                DataValue::None,
                DataValue::None,
                DataValue::Control(DIRTY_GAIN),
                DataValue::Control(DIRTY_GAIN),
                DataValue::Control(DIRTY_GAIN),
                DataValue::Control(DIRTY_GAIN),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        assert_ne!(dirty_out.len(), 0);
        assert!((node.gain_vocals_smoother.current - UNITY_GAIN).abs() > 0.01);

        node.gain_vocals = UNITY_GAIN;
        node.gain_drums = UNITY_GAIN;
        node.gain_bass = UNITY_GAIN;
        node.gain_melody = UNITY_GAIN;
        node.reset();

        assert!((node.gain_vocals_smoother.current - UNITY_GAIN).abs() < f32::EPSILON);
        assert!((node.gain_drums_smoother.current - UNITY_GAIN).abs() < f32::EPSILON);
        assert!((node.gain_bass_smoother.current - UNITY_GAIN).abs() < f32::EPSILON);
        assert!((node.gain_melody_smoother.current - UNITY_GAIN).abs() < f32::EPSILON);

        let mut fresh = DjStemMixerNode::default();
        let mut voc_reset = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        voc_reset.as_raw_mut().fill(1.0);
        let mut voc_fresh = pool.get_audio_buffer_zeroed(FRAMES, CHANNELS);
        voc_fresh.as_raw_mut().fill(1.0);

        let out_reset = node.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(voc_reset),
                DataValue::None,
                DataValue::None,
                DataValue::None,
                DataValue::Control(UNITY_GAIN),
                DataValue::Control(UNITY_GAIN),
                DataValue::Control(UNITY_GAIN),
                DataValue::Control(UNITY_GAIN),
            ]),
            FRAMES,
            &mut pool,
            &ctx,
        );
        let out_fresh = fresh.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(voc_fresh),
                DataValue::None,
                DataValue::None,
                DataValue::None,
                DataValue::Control(UNITY_GAIN),
                DataValue::Control(UNITY_GAIN),
                DataValue::Control(UNITY_GAIN),
                DataValue::Control(UNITY_GAIN),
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
                "DjStemMixer mismatch after reset: {a} vs {b}"
            );
        }
    }

    #[test]
    fn test_dj_mixer_and_stem_mixer_mono_inputs_in_stereo_graph() {
        let mut pool = AudioBufferPool::new();
        let frames = 64;
        let ctx = ProcessContext {
            channels: 2,
            ..ProcessContext::default()
        };

        let mut mixer = DjMixerNode::default();
        mixer.crossfader_smoother.set_immediate(0.0);
        let mut deck_a_mono = pool.get_audio_buffer(frames, 1);
        deck_a_mono.as_raw_mut().fill(0.8);
        let out_m = mixer.process_buffer(
            DataBatch::new(alloc::vec![
                DataValue::Audio(deck_a_mono),
                DataValue::None,
                DataValue::Control(0.0),
                DataValue::Control(0.0),
                DataValue::Control(1.0),
            ]),
            frames,
            &mut pool,
            &ctx,
        );
        let buf_m = out_m[0].as_audio().unwrap();
        assert!(
            (buf_m.get(frames - 1, 1).unwrap_or(0.0) - 0.8).abs() < 1e-4,
            "Mono deck_a in stereo DjMixer must reach last frame right channel"
        );
        out_m.return_to_pool(&mut pool);

        let mut stem_mixer = DjStemMixerNode::default();
        let mut voc_mono = pool.get_audio_buffer(frames, 1);
        voc_mono.as_raw_mut().fill(0.6);
        let out_s = stem_mixer.process_buffer(
            DataBatch::new(alloc::vec![DataValue::Audio(voc_mono)]),
            frames,
            &mut pool,
            &ctx,
        );
        let buf_s = out_s[0].as_audio().unwrap();
        assert!(
            (buf_s.get(frames - 1, 1).unwrap_or(0.0) - 0.6).abs() < 1e-4,
            "Mono vocals in stereo DjStemMixer must reach last frame right channel"
        );
        out_s.return_to_pool(&mut pool);
    }
}
