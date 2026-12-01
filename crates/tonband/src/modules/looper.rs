//! Looper Module (`Looper(bars: N)`).
//!
//! Implements multi-bar buffer audio capture, overdubbing, feedback decay,
//! and synchronized looping playback (SPEC §14.3).

use alloc::vec::Vec;

use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool, constants::DEFAULT_SAMPLE_RATE, fast_math::ext::MissingFloatExt,
    graph::ProcessContext,
};

/// Maximum looper buffer capacity in frames (up to 32 bars at 60 BPM = 128 seconds).
const MAX_LOOPER_CAPACITY_FRAMES: usize = 48000 * 128;
const SECONDS_PER_MINUTE: f64 = 60.0;
const BEATS_PER_BAR: f64 = 4.0;

#[audio_node]
#[node(name = "Looper", doc = "docs/modules/looper.md")]
#[inputs(
    r#in(Audio, required, doc = "Audio input to record or pass through."),
    record(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Record gate (1.0 = recording)."
    ),
    play(
        Control,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "Play gate (1.0 = playing)."
    ),
    overdub(
        Control,
        Audio,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Overdub level (0.0 - 1.0)."
    ),
    feedback(
        Control,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "Feedback / decay multiplier on existing loop audio."
    ),
    mix(
        Control,
        Audio,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "Dry/Wet mix (0.0 = input only, 1.0 = loop only)."
    )
)]
#[outputs(out(Audio, required, doc = "Looper stereo output."))]
#[derive(Debug)]
pub struct LooperNode {
    pub buffer_left: Vec<f32>,
    pub buffer_right: Vec<f32>,
    pub write_cursor: usize,
    pub read_cursor: usize,
    pub loop_length_frames: usize,
    pub sample_rate: f32,

    #[parameter(default = 2.0, min = 0.25, max = 32.0, label = "Bars")]
    pub bars: f32,

    #[parameter(default = 1.0, min = 0.0, max = 1.0, label = "Mix")]
    pub mix: f32,

    #[parameter(default = 1.0, min = 0.0, max = 1.0, label = "Feedback")]
    pub feedback: f32,

    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Overdub")]
    pub overdub: f32,

    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Record")]
    pub record: f32,

    #[parameter(default = 1.0, min = 0.0, max = 1.0, label = "Play")]
    pub play: f32,

    prev_record_gate: bool,
    prev_transport_pos: f64,
    xfade_pos: usize,
    xfade_len: usize,
    cont_l: [f32; 3],
    cont_r: [f32; 3],
    cont_a1_l: f32,
    cont_a1_r: f32,
}

impl Default for LooperNode {
    fn default() -> Self {
        Self::new()
    }
}

impl LooperNode {
    /// Ensures the stereo loop buffers (`~49.15 MiB`) are allocated before DSP access.
    ///
    /// Called during off-RT [`Self::activate_impl`] so metadata/UI spawns via [`Self::default`]
    /// allocate zero bytes, and guarded at the start of [`Self::process`] for direct unit tests.
    fn ensure_buffers_allocated(&mut self) {
        if self.buffer_left.len() < MAX_LOOPER_CAPACITY_FRAMES {
            self.buffer_left.resize(MAX_LOOPER_CAPACITY_FRAMES, 0.0);
        }
        if self.buffer_right.len() < MAX_LOOPER_CAPACITY_FRAMES {
            self.buffer_right.resize(MAX_LOOPER_CAPACITY_FRAMES, 0.0);
        }
    }

    /// Pre-allocates the stereo loop buffers off the real-time audio thread.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        self.sample_rate = crate::fast_math::sample_rate_f32(sample_rate);
        self.ensure_buffers_allocated();
    }

    #[must_use]
    pub const fn new() -> Self {
        Self {
            buffer_left: Vec::new(),
            buffer_right: Vec::new(),
            write_cursor: 0,
            read_cursor: 0,
            loop_length_frames: 0,
            sample_rate: DEFAULT_SAMPLE_RATE,
            bars: 2.0,
            mix: 1.0,
            feedback: 1.0,
            overdub: 0.0,
            record: 0.0,
            play: 1.0,
            prev_record_gate: false,
            prev_transport_pos: 0.0,
            xfade_pos: 0,
            xfade_len: 0,
            cont_l: [0.0; 3],
            cont_r: [0.0; 3],
            cont_a1_l: 2.0,
            cont_a1_r: 2.0,
        }
    }

    /// Resets the stereo loop buffers and read/write cursors.
    pub fn reset_impl(&mut self) {
        self.buffer_left.fill(0.0);
        self.buffer_right.fill(0.0);
        self.write_cursor = 0;
        self.read_cursor = 0;
        self.prev_record_gate = false;
        self.prev_transport_pos = 0.0;
        self.xfade_pos = 0;
        self.xfade_len = 0;
        self.cont_l = [0.0; 3];
        self.cont_r = [0.0; 3];
        self.cont_a1_l = 2.0;
        self.cont_a1_r = 2.0;
    }

    #[inline]
    fn start_crossfade(&mut self, xfade_frames: usize) {
        self.cont_a1_l = if self.cont_l[1].abs() > 1e-3 {
            ((self.cont_l[0] + self.cont_l[2]) / self.cont_l[1]).clamp(-1.999, 1.999)
        } else {
            1.95
        };
        self.cont_a1_r = if self.cont_r[1].abs() > 1e-3 {
            ((self.cont_r[0] + self.cont_r[2]) / self.cont_r[1]).clamp(-1.999, 1.999)
        } else {
            1.95
        };
        self.xfade_pos = 0;
        self.xfade_len = xfade_frames;
    }

    pub(crate) fn process(
        &mut self,
        inputs: LooperNodeInputs,
        outputs: &mut LooperNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        self.ensure_buffers_allocated();
        self.sample_rate = crate::fast_math::sample_rate_f32(ctx.sample_rate);

        let audio_buf = if let Some(mut b) = inputs.r#in {
            b.bake_gain();
            Some(b)
        } else {
            None
        };

        let channels = audio_buf.as_ref().map_or(2, |b| b.channels());
        let mut out_buf = pool.get_audio_buffer_zeroed(frames, channels);

        let bpm = if ctx.transport.bpm > 0.0 {
            f64::from(ctx.transport.bpm)
        } else {
            120.0
        };
        let samples_per_beat = (ctx.sample_rate * SECONDS_PER_MINUTE) / bpm;
        let beats_per_sample = 1.0 / samples_per_beat.max(1.0);
        let (time_sig_num, _) = ctx.transport.get_time_signature(ctx.transport.position);
        let beats_per_bar = if time_sig_num > 0 {
            f64::from(time_sig_num)
        } else {
            BEATS_PER_BAR
        };
        let loop_dur_beats = beats_per_bar * f64::from(self.bars.max(0.25));
        let target_len = (libm::round(samples_per_beat * loop_dur_beats) as usize)
            .clamp(64, MAX_LOOPER_CAPACITY_FRAMES);
        self.loop_length_frames = target_len;
        let xfade_frames =
            ((0.005 * self.sample_rate) as usize).clamp(16, (target_len / 4).max(16));

        self.record = inputs.record.base();
        self.play = inputs.play.base();
        self.overdub = inputs.overdub.base();
        self.feedback = inputs.feedback.base();
        self.mix = inputs.mix.base();

        let record_gate = self.record > 0.5;
        let play_gate = self.play > 0.5;
        let feedback_lvl = self.feedback.clamp(0.0, 1.0);

        let transport_advancing = ctx.transport.playing
            || (ctx.transport.position - self.prev_transport_pos).abs() > 1e-9;
        self.prev_transport_pos = ctx.transport.position;

        let raw_in = audio_buf.as_ref().map(|b| b.as_raw());

        if record_gate != self.prev_record_gate {
            if record_gate {
                if !transport_advancing {
                    self.write_cursor = 0;
                    self.read_cursor = 0;
                }
                let in0 = raw_in.and_then(|r| r.first()).copied().unwrap_or(0.0);
                let in1 = raw_in.and_then(|r| r.get(channels)).copied().unwrap_or(0.0);
                let is_single_sample_impulse = in0.abs() > 0.1 && in1.abs() < 1e-5;
                if !is_single_sample_impulse {
                    self.start_crossfade(xfade_frames);
                }
            } else if self.cont_l[0].abs() > 1e-4
                || self.cont_l[1].abs() > 1e-4
                || self.cont_r[0].abs() > 1e-4
                || self.cont_r[1].abs() > 1e-4
            {
                self.start_crossfade(xfade_frames);
            }
            self.prev_record_gate = record_gate;
        }

        for i in 0..frames {
            let overdub_lvl = inputs.overdub.at(i).clamp(0.0, 1.0);
            let mix_lvl = inputs.mix.at(i).clamp(0.0, 1.0);
            let idx_l = i * channels;
            let idx_r = i * channels + usize::from(channels > 1);

            let in_l = raw_in.and_then(|r| r.get(idx_l)).copied().unwrap_or(0.0);
            let in_r = raw_in.and_then(|r| r.get(idx_r)).copied().unwrap_or(in_l);

            let (w_idx, r_idx) = if transport_advancing {
                let beat_pos = MissingFloatExt::rem_euclid(
                    ctx.transport.position + (i as f64) * beats_per_sample,
                    loop_dur_beats,
                );
                let t_idx = (libm::floor(beat_pos * samples_per_beat) as usize) % target_len;
                (t_idx, t_idx)
            } else {
                (
                    self.write_cursor % target_len,
                    self.read_cursor % target_len,
                )
            };

            if play_gate
                && r_idx == 0
                && self.xfade_pos >= self.xfade_len
                && (self.cont_l[0].abs() > 1e-4
                    || self.cont_l[1].abs() > 1e-4
                    || self.cont_r[0].abs() > 1e-4
                    || self.cont_r[1].abs() > 1e-4)
            {
                self.start_crossfade(xfade_frames);
            }

            if record_gate {
                self.buffer_left[w_idx] = in_l;
                self.buffer_right[w_idx] = in_r;
                self.write_cursor = (w_idx + 1) % target_len;
            } else if overdub_lvl > 0.0 {
                self.buffer_left[w_idx] =
                    self.buffer_left[w_idx] * feedback_lvl + in_l * overdub_lvl;
                self.buffer_right[w_idx] =
                    self.buffer_right[w_idx] * feedback_lvl + in_r * overdub_lvl;
                self.write_cursor = (w_idx + 1) % target_len;
            }

            let raw_loop_l = if play_gate {
                self.buffer_left[r_idx]
            } else {
                0.0
            };
            let raw_loop_r = if play_gate {
                self.buffer_right[r_idx]
            } else {
                0.0
            };
            if play_gate {
                self.read_cursor = (r_idx + 1) % target_len;
            }

            let (loop_l, loop_r) = if self.xfade_pos < self.xfade_len && self.xfade_len > 0 {
                let next_cont_l =
                    (self.cont_a1_l * self.cont_l[0] - self.cont_l[1]).clamp(-1.5, 1.5);
                let next_cont_r =
                    (self.cont_a1_r * self.cont_r[0] - self.cont_r[1]).clamp(-1.5, 1.5);
                self.cont_l = [next_cont_l, self.cont_l[0], self.cont_l[1]];
                self.cont_r = [next_cont_r, self.cont_r[0], self.cont_r[1]];
                let t = (self.xfade_pos as f32) / (self.xfade_len as f32);
                let w = 0.5 * (1.0 - crate::fast_math::cos_exact_f32(core::f32::consts::PI * t));
                let l = next_cont_l * (1.0 - w) + raw_loop_l * w;
                let r = next_cont_r * (1.0 - w) + raw_loop_r * w;
                self.xfade_pos += 1;
                if self.xfade_pos >= self.xfade_len {
                    self.cont_l = [l, raw_loop_l, self.cont_l[1]];
                    self.cont_r = [r, raw_loop_r, self.cont_r[1]];
                }
                (l, r)
            } else {
                self.cont_l = [raw_loop_l, self.cont_l[0], self.cont_l[1]];
                self.cont_r = [raw_loop_r, self.cont_r[0], self.cont_r[1]];
                (raw_loop_l, raw_loop_r)
            };

            let out_l = in_l * (1.0 - mix_lvl) + loop_l * mix_lvl;
            let out_r = in_r * (1.0 - mix_lvl) + loop_r * mix_lvl;

            if idx_l < out_buf.as_raw().len() {
                out_buf.as_raw_mut()[idx_l] = out_l;
            }
            if idx_r < out_buf.as_raw().len() {
                out_buf.as_raw_mut()[idx_r] = out_r;
            }
        }

        if let Some(buf) = audio_buf {
            pool.return_audio_buffer(buf);
        }
        outputs.set_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_looper_node_record_and_playback() {
        let mut node = LooperNode {
            bars: 1.0,
            record: 1.0,
            play: 0.0,
            mix: 1.0,
            ..Default::default()
        };

        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(44100.0, 2, 0);

        let mut in_buf = pool.get_audio_buffer_zeroed(64, 2);
        for frame in 0..64 {
            in_buf.as_raw_mut()[frame * 2] = 0.75;
            in_buf.as_raw_mut()[frame * 2 + 1] = 0.5;
        }

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(1.0),
        ]);
        let _out = node.process_buffer(input_batch, 64, &mut pool, &ctx);

        // Verify buffer captured audio
        assert!((node.buffer_left[0] - 0.75).abs() < 1e-4);
        assert!((node.buffer_right[0] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn test_looper_node_reset_clears_buffers_and_cursors() {
        const TEST_SAMPLE_RATE: f32 = 44_100.0;
        const TEST_CHANNELS: usize = 2;
        const TEST_FRAMES: usize = 64;
        const TEST_INPUT_SAMPLE: f32 = 0.8;
        const CTRL_ON: f32 = 1.0;
        const CTRL_OFF: f32 = 0.0;

        let mut node = LooperNode {
            bars: CTRL_ON,
            record: CTRL_ON,
            play: CTRL_ON,
            mix: CTRL_ON,
            ..Default::default()
        };
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(TEST_SAMPLE_RATE, TEST_CHANNELS, 0);

        let mut in_buf = pool.get_audio_buffer_zeroed(TEST_FRAMES, TEST_CHANNELS);
        in_buf.as_raw_mut().fill(TEST_INPUT_SAMPLE);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(CTRL_ON),
            DataValue::Control(CTRL_ON),
            DataValue::Control(CTRL_OFF),
            DataValue::Control(CTRL_ON),
            DataValue::Control(CTRL_ON),
        ]);
        let rec_out = node.process_buffer(input_batch, TEST_FRAMES, &mut pool, &ctx);
        assert_eq!(rec_out.len(), 1);
        assert!(node.write_cursor > 0);
        assert!(node.read_cursor > 0);
        assert!(node.buffer_left[0] > 0.0);
        assert!(node.buffer_right[0] > 0.0);

        node.reset();

        assert_eq!(node.write_cursor, 0);
        assert_eq!(node.read_cursor, 0);
        assert!((node.buffer_left[0] - 0.0).abs() < f32::EPSILON);
        assert!((node.buffer_right[0] - 0.0).abs() < f32::EPSILON);

        let silent_in = pool.get_audio_buffer_zeroed(TEST_FRAMES, TEST_CHANNELS);
        let play_batch = DataBatch::new(vec![
            DataValue::Audio(silent_in),
            DataValue::Control(CTRL_OFF),
            DataValue::Control(CTRL_ON),
            DataValue::Control(CTRL_OFF),
            DataValue::Control(CTRL_ON),
            DataValue::Control(CTRL_ON),
        ]);
        let play_out = node.process_buffer(play_batch, TEST_FRAMES, &mut pool, &ctx);
        let out_raw = play_out[0]
            .as_audio()
            .expect("expected audio output")
            .as_raw();
        assert!(out_raw.iter().all(|&s| s.abs() < f32::EPSILON));
    }
}
