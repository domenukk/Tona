use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

mod modes;
#[cfg(test)]
mod tests;

use modes::ModeParams;

use super::grain_delay::DualGrainReader;
use crate::{
    fast_math::ext::{FastMathExt, MissingFloatExt},
    graph::{AudioBufferPool, ProcessContext},
};

const EMBEDDED_BUILD: bool = cfg!(any(target_os = "none", feature = "embedded-dsp"));
const MAX_DELAY_SECONDS: f32 = if EMBEDDED_BUILD { 0.32 } else { 2.0 };
const DRY_MAX_DELAY_SECONDS: f32 = 0.055;
const HERMITE_MARGIN_FRAMES: usize = 4;
const DEFAULT_TIME_SECONDS: f32 = 0.3;
const DEFAULT_FEEDBACK: f32 = 0.5;
const MAX_FEEDBACK: f32 = 0.99;
pub(super) const MAX_SPRING_FEEDBACK: f32 = 0.98;
const DEFAULT_MIX: f32 = 0.5;
const DEFAULT_SPREAD: f32 = 1.0;
const DEFAULT_GRAIN_SIZE_SECONDS: f32 = 0.05;
const DEFAULT_SEND_LEVEL: f32 = 1.0;
const DEFAULT_DAMPING: f32 = 0.5;
pub(super) const SPRING_ALLPASS_STAGES: usize = 4;
const MIN_FILTER_CHANNELS: usize = 8;
pub(super) const DEFAULT_STEREO_CHANNELS: usize = 2;
const SMOOTHER_TIME_CONSTANT_SECONDS: f32 = 0.012;
const PING_PONG_BOOL_THRESHOLD: f32 = 0.5;

/// Delay algorithm selector (`0..=3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, audio_engine_macros::ParamEnum)]
#[repr(u8)]
pub enum DelayMode {
    /// Stereo Hermite-interpolated feedback delay.
    #[default]
    #[param_enum(tag = "normal", aliases = ["stereo", "digital", "tape", "simple", "standard"])]
    Normal = 0,
    /// Cross-coupled stereo ping-pong delay.
    #[param_enum(tag = "ping_pong", aliases = ["pingpong", "ping"])]
    PingPong = 1,
    /// Dual-head pitch-shifting granular delay.
    #[param_enum(tag = "granular", aliases = ["grain", "grains"])]
    Granular = 2,
    /// Dispersive all-pass spring echo tank.
    #[param_enum(tag = "spring", aliases = ["spring_delay", "space_spring"])]
    Spring = 3,
}

const FB_HP_CUTOFF_HZ: f32 = 90.0;
const FB_LP_MAX_CUTOFF_HZ: f32 = 16_000.0;
const FB_LP_MIN_CUTOFF_HZ: f32 = 750.0;
const MIN_FILTER_ALPHA: f32 = 0.002;
const MAX_FILTER_ALPHA: f32 = 0.995;
pub(super) const HERMITE_C_HALF: f32 = 0.5;
pub(super) const HERMITE_C_ONE_HALF: f32 = 1.5;
pub(super) const HERMITE_C_TWO: f32 = 2.0;
pub(super) const HERMITE_C_TWO_HALF: f32 = 2.5;
pub(super) const HERMITE_READ_TAIL_MARGIN: usize = 3;
const MAX_GRAIN_RATIO_EXCURSION: f32 = 1.0;
const SILENCE_THRESHOLD: f32 = 0.001;
const MAX_REPETITIONS: u32 = 10_000;
const DRY_SMOOTHING_COEFF: f32 = 0.01;
const DRY_PARAM_EPSILON: f32 = 1.0e-6;

#[inline]
#[must_use]
fn required_buffer_frames(max_delay_seconds: f32, sample_rate: f32) -> usize {
    (max_delay_seconds * sample_rate) as usize + HERMITE_MARGIN_FRAMES
}

#[inline(always)]
#[must_use]
pub(super) fn eval_hermite4(y0: f32, y1: f32, y2: f32, y3: f32, frac: f32) -> f32 {
    let c1 = HERMITE_C_HALF * (y2 - y0);
    let c2 = y0 - HERMITE_C_TWO_HALF * y1 + HERMITE_C_TWO * y2 - HERMITE_C_HALF * y3;
    let c3 = HERMITE_C_ONE_HALF * (y1 - y2) + HERMITE_C_HALF * (y3 - y0);
    y1 + frac * (c1 + frac * (c2 + frac * c3))
}

/// Audio node that creates an echo effect.
#[audio_node]
#[node(name = "Delay", doc = "docs/modules/delay.md", bypassable)]
#[inputs(
    input(Audio, required, doc = "Audio input"),
    time(Control, Audio, min = 0.0, max = 2.0, default = 0.3, unit = "s", doc = "Delay time (seconds)"),
    feedback(Control, Audio, min = 0.0, max = 0.99, default = 0.5, doc = "Feedback amount"),
    mix(Control, Audio, min = 0.0, max = 1.0, default = 0.5, doc = "Dry/Wet mix"),
    mode(Control, enum_type = DelayMode, default = 0.0, doc = "Mode: 0=Normal, 1=PingPong, 2=Granular, 3=Spring"),
    spread(Control, Audio, min = 0.0, max = 1.0, default = 1.0, doc = "Stereo spread (`PingPong` and `Spring` mode)"),
    pitch(Control, Audio, min = -12.0, max = 12.0, default = 0.0, unit = "st", doc = "Grain pitch shift (semitones)"),
    size(Control, Audio, min = 0.01, max = 0.1, default = 0.05, unit = "s", doc = "Grain size"),
    send_level(Control, min = 0.0, max = 1.0, default = 1.0, doc = "Output/send level (0-1). 1.0 = unity/neutral. In a fully-wet parallel send this attenuates the wet contribution."),
    damping(Control, min = 0.0, max = 1.0, default = 0.5, doc = "High-frequency feedback damping (0=bright, 1=dark)")
)]
#[outputs(out(Audio, required, doc = "Delayed audio output"))]
#[derive(Debug)]
pub struct DelayNode {
    pub mode: f32,
    pub time: f32,
    pub feedback: f32,
    pub mix: f32,
    pub spread: f32,
    pub pitch: f32,
    pub size: f32,
    /// The `send_level` — output/send level (0-1), 1.0 = unity/neutral.
    pub send_level: f32,
    /// High-frequency feedback damping (`0.0..=1.0`, default `0.5`).
    pub damping: f32,
    pub sample_rate: f32,

    // Normal mode state
    pub buffer: Vec<f32>,
    pub write_cursor: usize,

    // Ping-pong mode state
    pub buffer_l: Vec<f32>,
    pub buffer_r: Vec<f32>,
    pub pp_write_cursor: usize,

    // Granular mode state
    pub grain_buffer: Vec<f32>,
    pub g_write_cursor: usize,
    /// Normalised grain phase of the first granular head (`[0, 1)`).
    pub grain_phase: f32,
    /// The two overlapping granular read heads.
    pub grain_reader: DualGrainReader,
    /// Last grain pitch (semitones) and its cached playback ratio.
    pub(super) grain_pitch_ratio: (f32, f32),

    // Spring delay mode state (dispersive all-pass filter cascade)
    pub spring_ap_l: [f32; SPRING_ALLPASS_STAGES],
    pub spring_ap_r: [f32; SPRING_ALLPASS_STAGES],

    pub time_smoother: crate::dsp::ParameterSmoother,
    pub feedback_smoother: crate::dsp::ParameterSmoother,
    pub mix_smoother: crate::dsp::ParameterSmoother,
    /// Per-sample ramp of `send_level` so automation never steps the output gain.
    pub send_level_smoother: crate::dsp::ParameterSmoother,
    /// Whether the first process call has been made; used to snap smoothers.
    first_process: bool,
    /// Warm analog tape-style feedback filtering state (lowpass + highpass per channel).
    pub fb_lp_state: Vec<f32>,
    pub fb_hp_state: Vec<f32>,
    /// Maximum delay horizon in seconds for pre-allocated ring buffers.
    pub max_delay_seconds: f32,
    /// Consecutive silent frames processed (fast-forwards once `>= ring + tail`).
    silent_frames: usize,
    /// Cached sample rate for parameter smoothers (`0.0` = uninitialized).
    last_smoother_sr: f32,
    /// Active delay mode from the previous processed block (zeroes shared ring on mode switches).
    last_active_mode: DelayMode,
}

impl DelayNode {
    /// `new()` function.
    #[must_use]
    pub fn new() -> Self {
        Self::with_max_delay(MAX_DELAY_SECONDS)
    }

    /// Creates a delay node whose maximum delay line spans `max_delay_seconds`.
    ///
    /// Heap allocation of the delay lines is deferred until [`Self::activate_impl`] (or first
    /// `process` call) so metadata/UI `default()` spawns incur zero multi-megabyte churn.
    #[must_use]
    pub fn with_max_delay(max_delay_seconds: f32) -> Self {
        let default_sr = crate::constants::DEFAULT_SAMPLE_RATE;
        Self {
            mode: 0.0,
            time: DEFAULT_TIME_SECONDS,
            feedback: DEFAULT_FEEDBACK,
            mix: DEFAULT_MIX,
            spread: DEFAULT_SPREAD,
            pitch: 0.0,
            size: DEFAULT_GRAIN_SIZE_SECONDS,
            send_level: DEFAULT_SEND_LEVEL,
            damping: DEFAULT_DAMPING,
            sample_rate: default_sr,
            buffer: Vec::new(),
            write_cursor: 0,
            buffer_l: Vec::new(),
            buffer_r: Vec::new(),
            pp_write_cursor: 0,
            grain_buffer: Vec::new(),
            g_write_cursor: 0,
            grain_phase: 0.0,
            grain_reader: DualGrainReader::new(),
            grain_pitch_ratio: (0.0, 1.0),
            spring_ap_l: [0.0; SPRING_ALLPASS_STAGES],
            spring_ap_r: [0.0; SPRING_ALLPASS_STAGES],
            time_smoother: crate::dsp::ParameterSmoother::new(
                DEFAULT_TIME_SECONDS,
                DRY_SMOOTHING_COEFF,
            ),
            feedback_smoother: crate::dsp::ParameterSmoother::new(
                DEFAULT_FEEDBACK,
                DRY_SMOOTHING_COEFF,
            ),
            mix_smoother: crate::dsp::ParameterSmoother::new(DEFAULT_MIX, DRY_SMOOTHING_COEFF),
            send_level_smoother: crate::dsp::ParameterSmoother::new(
                DEFAULT_SEND_LEVEL,
                DRY_SMOOTHING_COEFF,
            ),
            first_process: true,
            fb_lp_state: vec![0.0; MIN_FILTER_CHANNELS],
            fb_hp_state: vec![0.0; MIN_FILTER_CHANNELS],
            max_delay_seconds,
            silent_frames: usize::MAX / 2,
            last_smoother_sr: 0.0,
            last_active_mode: DelayMode::Normal,
        }
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        if let Some(v) = value.as_control()
            && matches!(name, "ping_pong" | "pingpong")
        {
            self.mode = if v >= PING_PONG_BOOL_THRESHOLD {
                DelayMode::PingPong as u8 as f32
            } else {
                DelayMode::Normal as u8 as f32
            };
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        match name {
            "ping_pong" | "pingpong" => Some(crate::graph::DataValue::Control(
                if self.mode_enum() == DelayMode::PingPong {
                    1.0
                } else {
                    0.0
                },
            )),
            _ => None,
        }
    }

    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::f64_to_f32_soft_free(sample_rate);
        if sr.is_finite() && sr > 0.0 {
            self.sample_rate = sr;
        }
        self.ensure_buffer_size(DEFAULT_STEREO_CHANNELS);
    }

    /// Precomputes sample-rate-invariant `(alpha_lp, alpha_hp)` feedback filter
    /// coefficients once per block so per-sample delay processing never invokes
    /// `powf`/`exp` transcendentals inside inner loops.
    #[inline]
    #[must_use]
    pub(super) fn feedback_filter_coeffs(&self) -> (f32, f32) {
        let sr = self.sample_rate.max(1.0);
        let damp = self.damping.clamp(0.0, 1.0);
        let lp_cutoff_hz = FB_LP_MAX_CUTOFF_HZ
            * MissingFloatExt::powf(FB_LP_MIN_CUTOFF_HZ / FB_LP_MAX_CUTOFF_HZ, damp);
        let alpha_lp = (1.0 - (-core::f32::consts::TAU * lp_cutoff_hz / sr).exp())
            .clamp(MIN_FILTER_ALPHA, MAX_FILTER_ALPHA);
        let alpha_hp = (1.0 - (-core::f32::consts::TAU * FB_HP_CUTOFF_HZ / sr).exp())
            .clamp(MIN_FILTER_ALPHA, MAX_FILTER_ALPHA);
        (alpha_lp, alpha_hp)
    }

    #[inline]
    pub(super) fn filter_feedback_channel(
        fb_lp_state: &mut [f32],
        fb_hp_state: &mut [f32],
        sample: f32,
        ch: usize,
        (alpha_lp, alpha_hp): (f32, f32),
    ) -> f32 {
        if ch >= fb_lp_state.len() || ch >= fb_hp_state.len() {
            return sample;
        }
        let lp = fb_lp_state[ch] + alpha_lp * (sample - fb_lp_state[ch]);
        fb_lp_state[ch] = if lp.is_finite() { lp } else { 0.0 };

        let hp_low = fb_hp_state[ch] + alpha_hp * (lp - fb_hp_state[ch]);
        fb_hp_state[ch] = if hp_low.is_finite() { hp_low } else { 0.0 };

        lp - fb_hp_state[ch]
    }

    #[inline]
    fn filter_feedback_with_coeffs(
        &mut self,
        sample: f32,
        ch: usize,
        fb_coeffs: (f32, f32),
    ) -> f32 {
        Self::filter_feedback_channel(
            &mut self.fb_lp_state,
            &mut self.fb_hp_state,
            sample,
            ch,
            fb_coeffs,
        )
    }

    /// Ensures all delay buffers are large enough for the current sample rate and channel count.
    /// Grows buffers if needed, preserving existing content where possible.
    fn ensure_buffer_size(&mut self, channels: usize) {
        let safe_channels = if EMBEDDED_BUILD {
            channels.max(DEFAULT_STEREO_CHANNELS)
        } else {
            channels.max(1)
        };
        let needed_frames = required_buffer_frames(self.max_delay_seconds, self.sample_rate);
        let needed_samples = needed_frames * safe_channels;
        if self.buffer.len() < needed_samples || !self.buffer.len().is_multiple_of(safe_channels) {
            self.buffer.resize(needed_samples, 0.0);
        }
        if !EMBEDDED_BUILD {
            if self.buffer_l.len() < needed_frames {
                self.buffer_l.resize(needed_frames, 0.0);
            }
            if self.buffer_r.len() < needed_frames {
                self.buffer_r.resize(needed_frames, 0.0);
            }
            if self.grain_buffer.len() < needed_frames {
                self.grain_buffer.resize(needed_frames, 0.0);
            }
        }
        let safe_ch = safe_channels.max(MIN_FILTER_CHANNELS);
        if self.fb_lp_state.len() < safe_ch {
            self.fb_lp_state.resize(safe_ch, 0.0);
            self.fb_hp_state.resize(safe_ch, 0.0);
        }
    }

    /// Returns the number of samples the delay tail continues producing
    /// output after input goes silent, based on delay time and feedback.
    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        if self.mode_enum() == DelayMode::Granular {
            let max_time = self.time + self.size * (1.0 + MAX_GRAIN_RATIO_EXCURSION);
            (max_time * self.sample_rate) as u32
        } else {
            let delay_samples = (self.time * self.sample_rate) as u32;
            if delay_samples == 0 {
                return 0;
            }
            let fb = self.feedback.clamp(0.0, MAX_FEEDBACK);
            if fb <= 0.0 {
                return delay_samples;
            }
            let mut gain = 1.0_f32;
            let mut reps = 0_u32;
            while gain > SILENCE_THRESHOLD && reps < MAX_REPETITIONS {
                gain *= fb;
                reps += 1;
            }
            delay_samples.saturating_mul(reps)
        }
    }

    /// Resets all internal DSP state (delay buffer and write cursor)
    /// without changing parameter values.
    pub fn reset_impl(&mut self) {
        self.buffer.fill(0.0);
        self.write_cursor = 0;
        self.buffer_l.fill(0.0);
        self.buffer_r.fill(0.0);
        self.pp_write_cursor = 0;
        self.grain_buffer.fill(0.0);
        self.g_write_cursor = 0;
        self.grain_phase = 0.0;
        self.grain_reader.reset();
        self.spring_ap_l = [0.0; SPRING_ALLPASS_STAGES];
        self.spring_ap_r = [0.0; SPRING_ALLPASS_STAGES];
        self.fb_lp_state.fill(0.0);
        self.fb_hp_state.fill(0.0);
        self.first_process = true;
        self.silent_frames = usize::MAX / 2;
        self.last_smoother_sr = 0.0;
        self.last_active_mode = self.mode_enum();
    }

    fn process_sample_with_coeffs(
        &mut self,
        input_sample: f32,
        delay_samples: f32,
        current_fb: f32,
        current_mix: f32,
        (ch, channels): (usize, usize),
        fb_coeffs: (f32, f32),
    ) -> f32 {
        let safe_channels = channels.max(1);
        let buf_frames = self.buffer.len() / safe_channels;
        let write_frame = self.write_cursor;
        let write_pos = write_frame * safe_channels + ch;

        // Write the dry input FIRST so sub-sample delay reads can
        // interpolate with the current frame's data.
        self.buffer[write_pos] = input_sample;

        let buf_frames_f = buf_frames as f32;
        let max_delay = (buf_frames.saturating_sub(HERMITE_READ_TAIL_MARGIN)) as f32;
        let clamped_delay = delay_samples.clamp(0.0, max_delay);
        let mut read_frame_float = write_frame as f32 - clamped_delay;
        if read_frame_float < 0.0 {
            read_frame_float += buf_frames_f;
            if read_frame_float < 0.0 {
                read_frame_float = crate::dsp::rem_euclid_f32(read_frame_float, buf_frames_f);
            }
        } else if read_frame_float >= buf_frames_f {
            read_frame_float -= buf_frames_f;
            if read_frame_float >= buf_frames_f {
                read_frame_float = crate::dsp::rem_euclid_f32(read_frame_float, buf_frames_f);
            }
        }
        let raw_floor = read_frame_float.fast_floor() as usize;
        let f1 = if raw_floor >= buf_frames {
            0
        } else {
            raw_floor
        };
        let frac = read_frame_float - raw_floor as f32;

        let f0 = if f1 == 0 { buf_frames - 1 } else { f1 - 1 };
        let mut f2 = f1 + 1;
        if f2 >= buf_frames {
            f2 -= buf_frames;
        }
        let mut f3 = f1 + 2;
        if f3 >= buf_frames {
            f3 -= buf_frames;
        }

        let delayed = eval_hermite4(
            self.buffer[f0 * safe_channels + ch],
            self.buffer[f1 * safe_channels + ch],
            self.buffer[f2 * safe_channels + ch],
            self.buffer[f3 * safe_channels + ch],
            frac,
        );

        let filtered_delayed = self.filter_feedback_with_coeffs(delayed, ch, fb_coeffs);
        let fb_sample = input_sample + filtered_delayed * current_fb;
        self.buffer[write_pos] = if fb_sample.is_finite() {
            fb_sample
        } else {
            0.0
        };

        input_sample * (1.0 - current_mix) + delayed * current_mix
    }

    #[inline]
    fn process_stereo_frame(
        &mut self,
        (in_0, in_1): (f32, f32),
        delay_samples: f32,
        current_fb: f32,
        current_mix: f32,
        buf_frames: usize,
        fb_coeffs: (f32, f32),
    ) -> (f32, f32) {
        let dry_mix = 1.0 - current_mix;
        let write_frame = self.write_cursor % buf_frames;
        let write_pos_0 = write_frame * DEFAULT_STEREO_CHANNELS;
        let write_pos_1 = write_pos_0 + 1;

        self.buffer[write_pos_0] = in_0;
        self.buffer[write_pos_1] = in_1;

        let max_delay = (buf_frames.saturating_sub(HERMITE_READ_TAIL_MARGIN)) as f32;
        let clamped_delay = delay_samples.clamp(0.0, max_delay);
        let read_frame_float = write_frame as f32 - clamped_delay;
        let read_frame_float_wrapped =
            crate::dsp::rem_euclid_f32(read_frame_float, buf_frames as f32);
        let floor_frame = read_frame_float_wrapped.fast_floor() as usize;
        let frac = read_frame_float_wrapped - floor_frame as f32;

        let f0 = (floor_frame + buf_frames - 1) % buf_frames;
        let f1 = floor_frame % buf_frames;
        let f2 = (floor_frame + 1) % buf_frames;
        let f3 = (floor_frame + 2) % buf_frames;

        let p0_0 = f0 * DEFAULT_STEREO_CHANNELS;
        let p1_0 = f1 * DEFAULT_STEREO_CHANNELS;
        let p2_0 = f2 * DEFAULT_STEREO_CHANNELS;
        let p3_0 = f3 * DEFAULT_STEREO_CHANNELS;

        let y0_0 = self.buffer[p0_0];
        let y1_0 = self.buffer[p1_0];
        let y2_0 = self.buffer[p2_0];
        let y3_0 = self.buffer[p3_0];

        let y0_1 = self.buffer[p0_0 + 1];
        let y1_1 = self.buffer[p1_0 + 1];
        let y2_1 = self.buffer[p2_0 + 1];
        let y3_1 = self.buffer[p3_0 + 1];

        let c1_0 = HERMITE_C_HALF * (y2_0 - y0_0);
        let c2_0 = y0_0 - HERMITE_C_TWO_HALF * y1_0 + HERMITE_C_TWO * y2_0 - HERMITE_C_HALF * y3_0;
        let c3_0 = HERMITE_C_ONE_HALF * (y1_0 - y2_0) + HERMITE_C_HALF * (y3_0 - y0_0);
        let delayed_0 = y1_0 + frac * (c1_0 + frac * (c2_0 + frac * c3_0));

        let c1_1 = HERMITE_C_HALF * (y2_1 - y0_1);
        let c2_1 = y0_1 - HERMITE_C_TWO_HALF * y1_1 + HERMITE_C_TWO * y2_1 - HERMITE_C_HALF * y3_1;
        let c3_1 = HERMITE_C_ONE_HALF * (y1_1 - y2_1) + HERMITE_C_HALF * (y3_1 - y0_1);
        let delayed_1 = y1_1 + frac * (c1_1 + frac * (c2_1 + frac * c3_1));

        let filtered_0 = self.filter_feedback_with_coeffs(delayed_0, 0, fb_coeffs);
        let filtered_1 = self.filter_feedback_with_coeffs(delayed_1, 1, fb_coeffs);

        let fb_0 = in_0 + filtered_0 * current_fb;
        let fb_1 = in_1 + filtered_1 * current_fb;
        self.buffer[write_pos_0] = if fb_0.is_finite() { fb_0 } else { 0.0 };
        self.buffer[write_pos_1] = if fb_1.is_finite() { fb_1 } else { 0.0 };

        self.write_cursor = (self.write_cursor + 1) % buf_frames;
        (
            in_0 * dry_mix + delayed_0 * current_mix,
            in_1 * dry_mix + delayed_1 * current_mix,
        )
    }

    fn process_normal_stereo_constant(
        &mut self,
        out_raw: &mut [f32],
        frames: usize,
        buf_frames: usize,
    ) {
        let smoothers_settled = !self.time_smoother.is_active()
            && !self.feedback_smoother.is_active()
            && !self.mix_smoother.is_active();
        if smoothers_settled {
            let delay_samples = self.time_smoother.target * self.sample_rate;
            let current_fb = self.feedback_smoother.target;
            let current_mix = self.mix_smoother.target;
            self.time_smoother.advance_n(frames);
            self.feedback_smoother.advance_n(frames);
            self.mix_smoother.advance_n(frames);

            if current_fb <= DRY_PARAM_EPSILON && current_mix <= DRY_PARAM_EPSILON && buf_frames > 0
            {
                let mut src_frame = 0;
                while src_frame < frames {
                    let write_frame = self.write_cursor % buf_frames;
                    let chunk_frames = (frames - src_frame).min(buf_frames - write_frame);
                    let dst_start = write_frame * DEFAULT_STEREO_CHANNELS;
                    let src_start = src_frame * DEFAULT_STEREO_CHANNELS;
                    let sample_count = chunk_frames * DEFAULT_STEREO_CHANNELS;
                    self.buffer[dst_start..dst_start + sample_count]
                        .copy_from_slice(&out_raw[src_start..src_start + sample_count]);
                    self.write_cursor = (write_frame + chunk_frames) % buf_frames;
                    src_frame += chunk_frames;
                }
                return;
            }

            let fb_coeffs = self.feedback_filter_coeffs();
            for i in 0..frames {
                let in_0 = out_raw[i * DEFAULT_STEREO_CHANNELS];
                let in_1 = out_raw[i * DEFAULT_STEREO_CHANNELS + 1];
                let (out_0, out_1) = self.process_stereo_frame(
                    (in_0, in_1),
                    delay_samples,
                    current_fb,
                    current_mix,
                    buf_frames,
                    fb_coeffs,
                );
                out_raw[i * DEFAULT_STEREO_CHANNELS] = out_0;
                out_raw[i * DEFAULT_STEREO_CHANNELS + 1] = out_1;
            }
        } else {
            let fb_coeffs = self.feedback_filter_coeffs();
            for i in 0..frames {
                let delay_samples = self.time_smoother.process() * self.sample_rate;
                let current_fb = self.feedback_smoother.process();
                let current_mix = self.mix_smoother.process();
                let in_0 = out_raw[i * DEFAULT_STEREO_CHANNELS];
                let in_1 = out_raw[i * DEFAULT_STEREO_CHANNELS + 1];
                let (out_0, out_1) = self.process_stereo_frame(
                    (in_0, in_1),
                    delay_samples,
                    current_fb,
                    current_mix,
                    buf_frames,
                    fb_coeffs,
                );
                out_raw[i * DEFAULT_STEREO_CHANNELS] = out_0;
                out_raw[i * DEFAULT_STEREO_CHANNELS + 1] = out_1;
            }
        }
    }

    fn process_normal_mode(
        &mut self,
        time_in: &crate::graph::Param<'_>,
        fb_in: &crate::graph::Param<'_>,
        mix_in: &crate::graph::Param<'_>,
        out_raw: &mut [f32],
        frames: usize,
        channels: usize,
    ) {
        let is_constant = time_in.is_constant() && fb_in.is_constant() && mix_in.is_constant();
        let buf_frames = self.buffer.len() / channels.max(1);

        if channels == DEFAULT_STEREO_CHANNELS && is_constant {
            self.process_normal_stereo_constant(out_raw, frames, buf_frames);
        } else if is_constant {
            let fb_coeffs = self.feedback_filter_coeffs();
            for i in 0..frames {
                let delay_samples = self.time_smoother.process() * self.sample_rate;
                let current_fb = self.feedback_smoother.process();
                let current_mix = self.mix_smoother.process();
                for ch in 0..channels {
                    let idx = i * channels + ch;
                    if idx >= out_raw.len() {
                        break;
                    }
                    let input_sample = out_raw[idx];
                    out_raw[idx] = self.process_sample_with_coeffs(
                        input_sample,
                        delay_samples,
                        current_fb,
                        current_mix,
                        (ch, channels),
                        fb_coeffs,
                    );
                }
                let next_cursor = self.write_cursor + 1;
                self.write_cursor = if next_cursor >= buf_frames {
                    0
                } else {
                    next_cursor
                };
            }
        } else {
            let fb_coeffs = self.feedback_filter_coeffs();
            let time_const = time_in.is_constant();
            let fb_const = fb_in.is_constant();
            let mix_const = mix_in.is_constant();
            for i in 0..frames {
                let current_time = if time_const {
                    self.time_smoother.process()
                } else {
                    time_in.at(i)
                };
                let current_fb = if fb_const {
                    self.feedback_smoother.process()
                } else {
                    fb_in.at(i)
                };
                let current_mix = if mix_const {
                    self.mix_smoother.process()
                } else {
                    mix_in.at(i)
                };
                let delay_samples = current_time * self.sample_rate;

                for ch in 0..channels {
                    let idx = i * channels + ch;
                    if idx >= out_raw.len() {
                        break;
                    }
                    let input_sample = out_raw[idx];
                    out_raw[idx] = self.process_sample_with_coeffs(
                        input_sample,
                        delay_samples,
                        current_fb,
                        current_mix,
                        (ch, channels),
                        fb_coeffs,
                    );
                }
                let next_cursor = self.write_cursor + 1;
                self.write_cursor = if next_cursor >= buf_frames {
                    0
                } else {
                    next_cursor
                };
            }
        }
    }

    /// Applies `send_level` with a per-sample ramp so level automation never steps.
    fn apply_send_level(&mut self, out_raw: &mut [f32], frames: usize, channels: usize) {
        self.send_level_smoother
            .set_target(self.send_level.clamp(0.0, DEFAULT_SEND_LEVEL));
        let settled = self.send_level_smoother.is_settled();
        if settled && self.send_level_smoother.current == DEFAULT_SEND_LEVEL {
            return;
        }
        let channels = channels.max(1);
        for frame in out_raw.chunks_exact_mut(channels).take(frames) {
            let level = self.send_level_smoother.process();
            for sample in frame {
                *sample *= level;
            }
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: DelayNodeInputs,
        outputs: &mut DelayNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        self.sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);
        self.ensure_buffer_size(context.channels);

        let mut audio_buf = if let Some(in_buf) = inputs.input {
            in_buf
        } else {
            pool.get_audio_buffer_zeroed(frames, context.channels)
        };

        if frames == 0 {
            outputs.set_out(audio_buf, pool);
            return;
        }

        let input_is_silent = audio_buf.is_silent() || audio_buf.gain() == 0.0;
        self.mode = inputs.mode.base();
        let current_mode = self.mode_enum();
        if EMBEDDED_BUILD && current_mode != self.last_active_mode {
            self.buffer.fill(0.0);
            self.write_cursor = 0;
            self.pp_write_cursor = 0;
            self.g_write_cursor = 0;
            self.grain_phase = 0.0;
            self.grain_reader.reset();
            self.spring_ap_l = [0.0; SPRING_ALLPASS_STAGES];
            self.spring_ap_r = [0.0; SPRING_ALLPASS_STAGES];
        }
        self.last_active_mode = current_mode;
        self.time = inputs.time.base();
        self.feedback = inputs.feedback.base();
        self.mix = inputs.mix.base();
        self.spread = inputs.spread.base();
        self.pitch = inputs.pitch.base();
        self.size = inputs.size.base();
        self.send_level = inputs.send_level.base();
        self.damping = inputs.damping.base();

        if (self.sample_rate - self.last_smoother_sr).abs() > 0.5 {
            let sr = self.sample_rate.max(1.0);
            let alpha = 1.0 - libm::expf(-1.0 / (SMOOTHER_TIME_CONSTANT_SECONDS.max(1e-6) * sr));
            for sm in [
                &mut self.time_smoother,
                &mut self.feedback_smoother,
                &mut self.mix_smoother,
                &mut self.send_level_smoother,
            ] {
                let (cur, tgt) = (sm.current, sm.target);
                *sm = crate::dsp::ParameterSmoother::new(cur, alpha);
                sm.set_target(tgt);
            }
            self.last_smoother_sr = self.sample_rate;
        }
        self.time_smoother.set_target(self.time);
        self.feedback_smoother.set_target(self.feedback);
        self.mix_smoother.set_target(self.mix);
        self.send_level_smoother
            .set_target(self.send_level.clamp(0.0, DEFAULT_SEND_LEVEL));

        if self.first_process {
            self.time_smoother.set_immediate(self.time);
            self.feedback_smoother.set_immediate(self.feedback);
            self.mix_smoother.set_immediate(self.mix);
            self.send_level_smoother
                .set_immediate(self.send_level.clamp(0.0, DEFAULT_SEND_LEVEL));
            self.first_process = false;
        }

        let channels = context.channels;
        let all_const = inputs.time.is_constant()
            && inputs.feedback.is_constant()
            && inputs.mix.is_constant()
            && inputs.spread.is_constant()
            && inputs.pitch.is_constant()
            && inputs.size.is_constant();
        if input_is_silent && all_const {
            let ring_frames = required_buffer_frames(self.max_delay_seconds, self.sample_rate);
            let settle_bound = ring_frames.saturating_add(self.tail_samples_impl() as usize);
            let is_dry_normal = self.mode_enum() == DelayMode::Normal
                && self.mix <= DRY_PARAM_EPSILON
                && self.mix_smoother.current <= DRY_PARAM_EPSILON
                && self.feedback <= DRY_PARAM_EPSILON
                && self.feedback_smoother.current <= DRY_PARAM_EPSILON;
            if self.silent_frames >= settle_bound || is_dry_normal {
                let safe_ch = channels.max(1);
                let buf_frames = self.buffer.len() / safe_ch;
                if self.silent_frames < ring_frames && buf_frames > 0 {
                    let mut rem = frames;
                    while rem > 0 {
                        let wf = self.write_cursor % buf_frames;
                        let chunk = rem.min(buf_frames - wf);
                        self.buffer[wf * safe_ch..(wf + chunk) * safe_ch].fill(0.0);
                        self.write_cursor = (wf + chunk) % buf_frames;
                        rem -= chunk;
                    }
                } else if buf_frames > 0 {
                    self.write_cursor = (self.write_cursor + frames) % buf_frames;
                }
                self.silent_frames = self.silent_frames.saturating_add(frames);
                self.time_smoother.advance_n(frames);
                self.feedback_smoother.advance_n(frames);
                self.mix_smoother.advance_n(frames);
                self.send_level_smoother.advance_n(frames);
                if !audio_buf.is_silent() {
                    audio_buf.make_silent();
                }
                self.ensure_buffer_size(channels);
                audio_buf.ensure_size(frames, channels);
                outputs.set_out(audio_buf, pool);
                return;
            }
        }
        if !input_is_silent {
            self.silent_frames = 0;
        }

        self.ensure_buffer_size(channels);
        audio_buf.ensure_size(frames, channels);
        audio_buf.bake_gain();
        let mode_params = ModeParams {
            time: inputs.time,
            feedback: inputs.feedback,
            mix: inputs.mix,
            spread: inputs.spread,
            pitch: inputs.pitch,
            size: inputs.size,
        };
        let out_raw = audio_buf.as_raw_mut();
        match self.mode_enum() {
            DelayMode::PingPong => {
                self.process_ping_pong_mode(out_raw, frames, channels, &mode_params);
            }
            DelayMode::Granular => {
                self.process_granular_mode(out_raw, frames, channels, &mode_params);
            }
            DelayMode::Spring => self.process_spring_mode(out_raw, frames, channels, &mode_params),
            DelayMode::Normal => self.process_normal_mode(
                &inputs.time,
                &inputs.feedback,
                &inputs.mix,
                out_raw,
                frames,
                channels,
            ),
        }

        self.apply_send_level(audio_buf.as_raw_mut(), frames, channels);

        outputs.set_out(audio_buf, pool);
    }
}

impl Default for DelayNode {
    fn default() -> Self {
        Self::new()
    }
}

impl DelayNode {
    /// A transparent delay: zero time, no feedback and fully dry. Used where the
    /// node serves as a per-track micro-timing offset rather than an echo.
    #[must_use]
    pub fn dry() -> Self {
        let mut node = Self::with_max_delay(DRY_MAX_DELAY_SECONDS);
        node.time = 0.0;
        node.feedback = 0.0;
        node.mix = 0.0;
        node.time_smoother = crate::dsp::ParameterSmoother::new(0.0, DRY_SMOOTHING_COEFF);
        node.feedback_smoother = crate::dsp::ParameterSmoother::new(0.0, DRY_SMOOTHING_COEFF);
        node.mix_smoother = crate::dsp::ParameterSmoother::new(0.0, DRY_SMOOTHING_COEFF);
        node
    }
}
