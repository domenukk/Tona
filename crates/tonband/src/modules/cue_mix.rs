use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::graph::{AudioBufferPool, DataValue, ProcessContext};

/// Listed maximum `metronome_sound` preset index (`0..=2`).
const MAX_METRONOME_SOUND: f32 = 2.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CueMixState {
    pub cue_mix: f32, // 0.0 = Cue only, 0.5 = Both, 1.0 = Master only
    pub metronome_volume: f32,
    pub metronome_sound: f32,
}

impl Default for CueMixState {
    fn default() -> Self {
        Self {
            cue_mix: 1.0,
            metronome_volume: 0.0,
            metronome_sound: 0.0,
        }
    }
}

crate::impl_node_state!(CueMixState, "CueMix", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            "cue_mix" => Some(0),
            "metronome_volume" => Some(1),
            "metronome_sound" => Some(2),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        match idx {
            0 => self.cue_mix = value.clamp(0.0, 1.0),
            1 => self.metronome_volume = value.clamp(0.0, 1.0),
            2 => self.metronome_sound = value.clamp(0.0, MAX_METRONOME_SOUND),
            _ => {}
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        match idx {
            0 => Some(self.cue_mix),
            1 => Some(self.metronome_volume),
            2 => Some(self.metronome_sound),
            _ => None,
        }
    }
});

/// Smoothing time constant for the cue/master balance knob (10 ms).
const CUE_MIX_SMOOTHING_SECS: f32 = 0.01;
/// Sample-rate change tolerance (Hz) triggering smoother retuning.
const SAMPLE_RATE_EPSILON_HZ: f32 = 0.5;

/// Headphone cue and master bus blend with tempo-synced metronome click.
#[derive(Debug)]
#[audio_node]
#[node(name = "CueMix", doc = "docs/modules/cue_mix.md", manual_state)]
#[inputs(
    master_in(Audio, required, doc = "Master In"),
    cue_in(Audio, required, doc = "Cue In"),
    cue_mix(Control, default = 1.0, min = 0.0, max = 1.0, doc = "Cue Mix")
)]
#[outputs(out(Audio, required, doc = "Mixed Output"))]
pub struct CueMixNode {
    pub cue_mix: f32,
    #[parameter(label = "Click Vol", default = 0.0, min = 0.0, max = 1.0)]
    pub metronome_volume: f32,
    #[parameter(label = "Click Sound", default = 0.0, min = 0.0, max = 2.0, integer)]
    pub metronome_sound: f32,
    pub smoother: crate::dsp::ParameterSmoother,
    last_sample_rate: f32,
}

impl Default for CueMixNode {
    fn default() -> Self {
        let default_sr = crate::constants::DEFAULT_SAMPLE_RATE;
        Self {
            cue_mix: 1.0,
            metronome_volume: 0.0,
            metronome_sound: 0.0,
            smoother: crate::dsp::ParameterSmoother::new_with_time_constant(
                1.0,
                CUE_MIX_SMOOTHING_SECS,
                f64::from(default_sr),
            ),
            last_sample_rate: default_sr,
        }
    }
}

impl CueMixNode {
    /// Retunes the cue/master mix smoother for `sample_rate`.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr_f32 = crate::fast_math::sample_rate_f32(sample_rate);
        self.last_sample_rate = sr_f32;
        self.smoother
            .set_alpha_from_time_constant(CUE_MIX_SMOOTHING_SECS, f64::from(sr_f32));
    }

    pub(crate) fn process(
        &mut self,
        inputs: CueMixNodeInputs,
        outputs: &mut CueMixNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let sr_f32 = crate::fast_math::sample_rate_f32(context.sample_rate);
        if (sr_f32 - self.last_sample_rate).abs() > SAMPLE_RATE_EPSILON_HZ {
            self.activate_impl(f64::from(sr_f32), frames);
        }
        let mut master_buf = if let Some(mut buf) = inputs.master_in {
            buf.bake_gain();
            buf
        } else {
            pool.get_audio_buffer_zeroed(frames, context.channels)
        };
        self.smoother.set_target(inputs.cue_mix.base());
        let channels = master_buf.channels().max(1);
        let safe_frames = frames.min(master_buf.frames());

        let m_raw = master_buf.as_raw_mut();
        if let Some(mut cue_buf) = inputs.cue_in {
            cue_buf.bake_gain();
            let cue_channels = cue_buf.channels().max(1);
            let c_raw = cue_buf.as_raw();
            for f in 0..safe_frames {
                let mix = self.smoother.process();
                let master_vol = mix;
                let cue_vol = 1.0 - mix;
                for ch in 0..channels {
                    let idx = f * channels + ch;
                    let c_ch = ch.min(cue_channels - 1);
                    let cue_sample = c_raw.get(f * cue_channels + c_ch).copied().unwrap_or(0.0);
                    m_raw[idx] = m_raw[idx] * master_vol + cue_sample * cue_vol;
                }
            }
            pool.return_audio_buffer(cue_buf);
        } else {
            // If no cue_in is connected, just apply master vol
            for f in 0..safe_frames {
                let mix = self.smoother.process();
                for ch in 0..channels {
                    let idx = f * channels + ch;
                    m_raw[idx] *= mix;
                }
            }
        }

        if self.metronome_volume > 0.0 && context.transport.playing {
            let sr = context.sample_rate as f32;
            let bpm = context.transport.bpm.max(20.0);
            let samples_per_beat = ((sr * 60.0) / bpm).max(1.0) as usize;
            let click_len = (sr * 0.020) as usize;
            let base_freq = match self.metronome_sound as u8 {
                1 => 1000.0_f32, // Rim / Beep
                2 => 680.0_f32,  // Woodblock
                3 => 540.0_f32,  // Cowbell
                _ => 1400.0_f32, // Click
            };
            let start_frame = context.transport.position_samples.max(0) as usize;
            for f in 0..frames {
                let abs_frame = start_frame + f;
                let beat_idx = abs_frame / samples_per_beat;
                let beat_sample = abs_frame % samples_per_beat;
                if beat_sample < click_len {
                    let is_accent = beat_idx.is_multiple_of(4);
                    let freq = if is_accent {
                        base_freq * 1.5
                    } else {
                        base_freq
                    };
                    let t = beat_sample as f32 / sr;
                    let attack = (beat_sample as f32 / 64.0).min(1.0);
                    let window = f32::midpoint(
                        1.0,
                        crate::fast_math::fast_cos(
                            core::f32::consts::PI * (beat_sample as f32 / click_len.max(1) as f32),
                        ),
                    );
                    let env = attack * window * crate::fast_math::fast_exp(-t * 120.0);
                    let wave = if (self.metronome_sound as u8) == 3 {
                        f32::midpoint(
                            crate::fast_math::fast_sin(core::f32::consts::TAU * freq * t),
                            crate::fast_math::fast_sin(core::f32::consts::TAU * freq * 1.48 * t),
                        )
                    } else {
                        crate::fast_math::fast_sin(core::f32::consts::TAU * freq * t)
                    };
                    let scale = if is_accent { 1.0 } else { 0.7 };
                    let click = wave * env * self.metronome_volume * scale;
                    for ch in 0..channels {
                        let idx = f * channels + ch;
                        m_raw[idx] += click;
                    }
                }
            }
        }

        outputs.set_out(master_buf, pool);
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) {
        // Consume `value` by move (the `#[audio_node]` macro passes it by value).
        // Mirrors `DataValue::as_control` semantics without borrowing.
        let control_value = match value {
            DataValue::Control(v) => Some(v),
            DataValue::Automation(buf) => buf.as_raw().first().copied(),
            DataValue::Audio(buf) => buf.as_raw().first().copied(),
            _ => None,
        };
        if let Some(v) = control_value {
            match name {
                "cue_mix" => {
                    self.cue_mix = v;
                    self.smoother.set_target(v);
                }
                "metronome_volume" => {
                    self.metronome_volume = v.clamp(0.0, 1.0);
                }
                "metronome_sound" => {
                    self.metronome_sound = v.clamp(0.0, MAX_METRONOME_SOUND);
                }
                _ => {}
            }
        }
    }

    pub fn set_parameter(&mut self, name: &str, value: DataValue) {
        self.set_parameter_impl(name, value);
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        match name {
            "cue_mix" => Some(DataValue::Control(self.cue_mix)),
            "metronome_volume" => Some(DataValue::Control(self.metronome_volume)),
            "metronome_sound" => Some(DataValue::Control(self.metronome_sound)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode};

    const SAMPLE_RATE: f64 = 44100.0;
    const FRAMES: usize = 128;

    #[test]
    fn test_cue_mix_full_master() {
        // cue_mix=1.0 means master only, cue signal should be ignored.
        let mut node = CueMixNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let mut master_buf = pool.get_audio_buffer(FRAMES, 1);
        master_buf.as_raw_mut().fill(0.8);
        let mut cue_buf = pool.get_audio_buffer(FRAMES, 1);
        cue_buf.as_raw_mut().fill(0.2);

        // Pre-settle the smoother
        for _ in 0..10 {
            let m = pool.get_audio_buffer(FRAMES, 1);
            let c = pool.get_audio_buffer(FRAMES, 1);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(m),
                DataValue::Audio(c),
                DataValue::Control(1.0),
            ]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        master_buf = pool.get_audio_buffer(FRAMES, 1);
        master_buf.as_raw_mut().fill(0.8);
        cue_buf = pool.get_audio_buffer(FRAMES, 1);
        cue_buf.as_raw_mut().fill(0.2);

        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(master_buf),
            DataValue::Audio(cue_buf),
            DataValue::Control(1.0), // full master
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        // Last samples should be near 0.8 (master only)
        let last = out_buf.as_raw()[FRAMES - 1];
        assert!(
            (last - 0.8).abs() < 0.05,
            "Full master mix should output ~0.8, got {last}"
        );
    }

    #[test]
    fn test_cue_mix_full_cue() {
        // cue_mix=0.0 means cue only, master should be silenced.
        let mut node = CueMixNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Pre-settle
        for _ in 0..10 {
            let m = pool.get_audio_buffer(FRAMES, 1);
            let c = pool.get_audio_buffer(FRAMES, 1);
            let batch = DataBatch::new(alloc::vec![
                DataValue::Audio(m),
                DataValue::Audio(c),
                DataValue::Control(0.0),
            ]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        let mut master_buf = pool.get_audio_buffer(FRAMES, 1);
        master_buf.as_raw_mut().fill(0.8);
        let mut cue_buf = pool.get_audio_buffer(FRAMES, 1);
        cue_buf.as_raw_mut().fill(0.3);

        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(master_buf),
            DataValue::Audio(cue_buf),
            DataValue::Control(0.0), // full cue
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        // Last samples should be near 0.3 (cue only)
        let last = out_buf.as_raw()[FRAMES - 1];
        assert!(
            (last - 0.3).abs() < 0.05,
            "Full cue mix should output ~0.3, got {last}"
        );
    }

    #[test]
    fn test_cue_mix_no_cue_input_scales_master() {
        // Without a cue input, the master signal should be scaled by the mix value.
        // The ParameterSmoother has tau=0.01s so we need enough samples to converge.
        let mut node = CueMixNode {
            cue_mix: 0.5,
            metronome_volume: 0.0,
            metronome_sound: 0.0,
            smoother: crate::dsp::ParameterSmoother::new_with_time_constant(
                0.5,
                CUE_MIX_SMOOTHING_SECS,
                SAMPLE_RATE,
            ),
            last_sample_rate: SAMPLE_RATE as f32,
        };
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Process enough blocks for the smoother to fully converge at 0.5
        for _ in 0..50 {
            let mut m = pool.get_audio_buffer(FRAMES, 1);
            m.as_raw_mut().fill(1.0);
            let batch = DataBatch::new(alloc::vec![DataValue::Audio(m), DataValue::Control(0.5),]);
            node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        }

        let mut master_buf = pool.get_audio_buffer(FRAMES, 1);
        master_buf.as_raw_mut().fill(1.0);

        let batch = DataBatch::new(alloc::vec![
            DataValue::Audio(master_buf),
            DataValue::Control(0.5), // mix = 0.5
        ]);
        let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let last = out_buf.as_raw()[FRAMES - 1];
        assert!(
            (last - 0.5).abs() < 0.05,
            "Without cue input, mix=0.5 should scale master to ~0.5, got {last}"
        );
    }

    #[test]
    fn test_cue_mix_parameter_get_set() {
        let mut node = CueMixNode::default();
        node.set_parameter_impl("cue_mix", DataValue::Control(0.3));
        assert_eq!(node.cue_mix, 0.3);

        let val = node.get_parameter_impl("cue_mix");
        match val {
            Some(DataValue::Control(v)) => {
                assert!((v - 0.3).abs() < 1e-6, "Expected cue_mix=0.3, got {v}");
            }
            other => panic!("Expected Some(Control(0.3)), got {other:?}"),
        }

        assert!(node.get_parameter_impl("nonexistent").is_none());
    }

    #[test]
    fn test_cue_mix_state_parameter_index() {
        use crate::data_model::NodeState;
        let state = CueMixState::default();
        assert_eq!(state.parameter_index("cue_mix"), Some(0));
        assert_eq!(state.parameter_index("metronome_volume"), Some(1));
        assert_eq!(state.parameter_index("metronome_sound"), Some(2));
        assert!(state.parameter_index("nonexistent").is_none());
        assert_eq!(state.get_parameter_fast(0), Some(1.0));
        assert_eq!(state.get_parameter_fast(1), Some(0.0));
        assert_eq!(state.get_parameter_fast(2), Some(0.0));
        assert!(state.get_parameter_fast(3).is_none());
    }
}
