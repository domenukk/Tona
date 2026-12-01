use alloc::vec::Vec;
use core::f32::consts::PI;

use serde::{Deserialize, Serialize};

use crate::{
    dsp::soft_clip,
    graph::{AudioBufferExt, AudioBufferPool, DataValue, ProcessContext},
};

/// Maximum number of all-pass filter stages the phaser supports.
/// Matches the `stages` input maximum of 12.
const MAX_STAGES: usize = 12;
/// Minimum number of active all-pass filter stages.
const MIN_STAGES: usize = 1;
/// Default number of active all-pass filter stages.
const DEFAULT_STAGES: u32 = 4;
/// Default LFO rate in Hz.
const DEFAULT_RATE_HZ: f32 = 0.5;
/// Minimum clamped LFO rate in Hz.
const MIN_RATE_HZ: f32 = 0.0;
/// Maximum clamped LFO rate in Hz.
const MAX_RATE_HZ: f32 = 20.0;
/// Default LFO depth (`0.0..=1.0`).
const DEFAULT_DEPTH: f32 = 0.5;
/// Default feedback amount (`0.0..=0.99`).
const DEFAULT_FEEDBACK: f32 = 0.5;
/// Maximum feedback amount before self-oscillation.
const MAX_FEEDBACK: f32 = 0.99;
/// Default dry/wet mix (`0.0..=1.0`).
const DEFAULT_MIX: f32 = 0.5;
/// Minimum all-pass sweep frequency in Hz.
const MIN_SWEEP_FREQ_HZ: f32 = 200.0;
/// All-pass sweep frequency range in Hz at full depth.
const SWEEP_RANGE_HZ: f32 = 4_000.0;
/// Maximum sweep cutoff as a fraction of sample rate to stay safely below Nyquist.
const MAX_SWEEP_SR_RATIO: f32 = 0.45;
/// Quadrature LFO phase offset (`0.25` cycles = 90 degrees) for stereo right channel.
const STEREO_QUADRATURE_OFFSET: f32 = 0.25;
/// Parameter smoothing time constant in seconds (5 ms).
const SMOOTH_TIME_SECONDS: f32 = 0.005;
/// Scale factor converting bipolar sine `[-1, 1]` to unipolar `[0, 1]`.
const LFO_HALF_SCALE: f32 = 0.5;
/// TPT first-order all-pass projection gain (`ap = 2 * lp - x`).
const TPT_ALLPASS_LP_GAIN: f32 = 2.0;
/// Maximum supported multi-channel state per all-pass stage.
const MAX_FILTER_CHANNELS: usize = 16;
/// Minimum crossfade length in samples when changing `stages` dynamically.
const MIN_STAGE_XFADE_SAMPLES: u32 = 32;

/// `PhaserState` struct.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PhaserState {
    /// The `rate`.
    pub rate: f32,
    /// The `depth`.
    pub depth: f32,
    /// The `feedback`.
    pub feedback: f32,
    /// The `stages`.
    pub stages: u32,
    /// The `mix`.
    pub mix: f32,
}
impl Default for PhaserState {
    fn default() -> Self {
        Self {
            rate: DEFAULT_RATE_HZ,
            depth: DEFAULT_DEPTH,
            feedback: DEFAULT_FEEDBACK,
            stages: DEFAULT_STAGES,
            mix: DEFAULT_MIX,
        }
    }
}

/// Topology-Preserving Transform (TPT) first-order all-pass filter stage.
///
/// Using trapezoidal integrator state `s` guarantees exact unity DC gain (`H(1) = 1`)
/// with zero LFO-derivative modulation artifacts when cutoff `g_lp` varies at audio rate.
#[derive(Debug)]
pub struct AllPassFilter {
    state: [f32; MAX_FILTER_CHANNELS],
}
impl AllPassFilter {
    #[must_use]
    const fn new() -> Self {
        Self {
            state: [0.0; MAX_FILTER_CHANNELS],
        }
    }
    #[inline]
    fn process(&mut self, sample: f32, g_lp: f32, ch: usize) -> f32 {
        if !sample.is_finite() {
            self.state[ch] = 0.0;
            return 0.0;
        }
        let s = if self.state[ch].is_finite() {
            self.state[ch]
        } else {
            0.0
        };
        let v = (sample - s) * g_lp;
        let lp = v + s;
        let next_state = lp + v;
        self.state[ch] = if next_state.is_finite() {
            next_state
        } else {
            0.0
        };
        TPT_ALLPASS_LP_GAIN * lp - sample
    }
}
use audio_engine_macros::audio_node;

/// `PhaserNode` struct.
#[audio_node]
#[node(
    name = "Phaser",
    doc = "docs/modules/phaser.md",
    bypassable,
    manual_state
)]
#[inputs(
    r#in(Audio, required, doc = "Audio Input"),
    rate(
        Control,
        default = 0.5,
        min = 0.1,
        max = 10.0,
        unit = "Hz",
        doc = "LFO Rate (Hz)"
    ),
    depth(Control, default = 0.5, min = 0.0, max = 1.0, doc = "LFO Depth (0-1)"),
    feedback(Control, default = 0.5, min = 0.0, max = 0.99, doc = "Feedback (0-1)"),
    stages(Control, default = 4.0, min = 2.0, max = 12.0, doc = "Stages (2-12)"),
    mix(
        Control,
        Audio,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Dry/Wet Mix (0-1)"
    )
)]
#[outputs(out(Audio, required, doc = "Audio Output"))]
#[derive(Debug)]
pub struct PhaserNode {
    /// The `rate`.
    pub rate: f32,
    /// The `depth`.
    pub depth: f32,
    /// The `feedback`.
    pub feedback: f32,
    /// The `stages`.
    pub stages: f32,
    /// The `mix`.
    pub mix: f32,
    /// Pre-allocated all-pass filters (up to `MAX_STAGES`).
    pub filters: Vec<AllPassFilter>,
    /// Number of currently active filter stages.
    pub num_active_stages: usize,
    /// Previous stage count during a smooth stage-count transition crossfade.
    pub prev_active_stages: usize,
    /// Remaining samples in the active stage-count crossfade (`0` when settled).
    pub stage_xfade_rem: u32,
    /// Total samples in the active stage-count crossfade.
    pub stage_xfade_total: u32,
    pub lfo_phase: f32,
    pub lfo_phase_u64: u64,
    pub last_synced_lfo_phase: f32,
    pub last_output: [f32; MAX_FILTER_CHANNELS],
    pub depth_smoother: crate::dsp::ParameterSmoother,
    pub feedback_smoother: crate::dsp::ParameterSmoother,
    pub mix_smoother: crate::dsp::ParameterSmoother,
    sample_rate: f32,
    first_process: bool,
}

#[inline]
fn retune_phaser_smoother_f32(
    smoother: &mut crate::dsp::ParameterSmoother,
    tc_secs: f32,
    sample_rate: f32,
) {
    let alpha = (1.0
        - crate::fast_math::fast_exp(-1.0 / (tc_secs.max(1e-6) * sample_rate.max(1.0))))
    .clamp(0.0, 1.0);
    let cur = smoother.current;
    let tgt = smoother.target;
    *smoother = crate::dsp::ParameterSmoother::new(cur, alpha);
    smoother.target = tgt;
}

impl Default for PhaserNode {
    fn default() -> Self {
        let mut filters = Vec::with_capacity(MAX_STAGES);
        for _ in 0..MAX_STAGES {
            filters.push(AllPassFilter::new());
        }
        let default_sr = crate::constants::DEFAULT_SAMPLE_RATE;
        let alpha = (1.0 - crate::fast_math::fast_exp(-1.0 / (SMOOTH_TIME_SECONDS * default_sr)))
            .clamp(0.0, 1.0);
        Self {
            rate: DEFAULT_RATE_HZ,
            depth: DEFAULT_DEPTH,
            feedback: DEFAULT_FEEDBACK,
            stages: DEFAULT_STAGES as f32,
            mix: DEFAULT_MIX,
            filters,
            num_active_stages: DEFAULT_STAGES as usize,
            prev_active_stages: DEFAULT_STAGES as usize,
            stage_xfade_rem: 0,
            stage_xfade_total: 1,
            lfo_phase: 0.0,
            lfo_phase_u64: 0,
            last_synced_lfo_phase: 0.0,
            last_output: [0.0; MAX_FILTER_CHANNELS],
            depth_smoother: crate::dsp::ParameterSmoother::new(DEFAULT_DEPTH, alpha),
            feedback_smoother: crate::dsp::ParameterSmoother::new(DEFAULT_FEEDBACK, alpha),
            mix_smoother: crate::dsp::ParameterSmoother::new(DEFAULT_MIX, alpha),
            sample_rate: default_sr,
            first_process: true,
        }
    }
}

impl PhaserNode {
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

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        let crate::graph::GraphMessage::Custom(custom) = message else {
            return;
        };
        if let Some(state) = custom.as_any().downcast_ref::<PhaserState>() {
            if state.rate.is_finite() {
                self.rate = state.rate;
            }
            if state.depth.is_finite() {
                self.depth = state.depth;
            }
            if state.feedback.is_finite() {
                self.feedback = state.feedback;
            }
            self.stages = state.stages as f32;
            if state.mix.is_finite() {
                self.mix = state.mix;
            }
        }
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    /// Returns the number of samples the phaser tail continues producing
    /// output after input goes silent, based on the all-pass filter stages
    /// and feedback amount.
    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        const MAX_REPETITIONS: u32 = 10_000;
        const LN_001_NEG: f32 = -6.907_755_4;

        let stage_delay = self.num_active_stages as u32;
        let fb = self.feedback.clamp(0.0, MAX_FEEDBACK);
        if fb <= 0.001 || stage_delay == 0 {
            return stage_delay;
        }
        let reps = libm::ceilf(LN_001_NEG / libm::logf(fb));
        let reps_u32 = if reps.is_finite() && reps > 0.0 {
            (reps as u32).min(MAX_REPETITIONS)
        } else {
            MAX_REPETITIONS
        };
        stage_delay.saturating_mul(reps_u32)
    }

    /// Resets all internal DSP state (all-pass filters, LFO phase,
    /// last output) without changing parameter values.
    pub fn reset_impl(&mut self) {
        for filter in &mut self.filters {
            filter.state = [0.0; MAX_FILTER_CHANNELS];
        }
        self.prev_active_stages = self.num_active_stages;
        self.stage_xfade_rem = 0;
        self.stage_xfade_total = 1;
        self.lfo_phase = 0.0;
        self.lfo_phase_u64 = 0;
        self.last_synced_lfo_phase = 0.0;
        self.last_output = [0.0; MAX_FILTER_CHANNELS];
        self.first_process = true;
    }

    fn sync_stage_transition(
        &mut self,
        desired_stages: usize,
        sample_rate: f32,
        snap_immediate: bool,
    ) {
        if snap_immediate {
            self.num_active_stages = desired_stages;
            self.prev_active_stages = desired_stages;
            self.stage_xfade_rem = 0;
            return;
        }
        if desired_stages != self.num_active_stages {
            let warm_stages = self.num_active_stages.max(self.prev_active_stages);
            for filter in self
                .filters
                .iter_mut()
                .take(desired_stages)
                .skip(warm_stages)
            {
                filter.state = [0.0; MAX_FILTER_CHANNELS];
            }
            if self.stage_xfade_rem == 0 {
                self.prev_active_stages = self.num_active_stages;
            }
            self.num_active_stages = desired_stages;
            let xfade_len =
                ((sample_rate * SMOOTH_TIME_SECONDS) as u32).max(MIN_STAGE_XFADE_SAMPLES);
            self.stage_xfade_total = xfade_len;
            self.stage_xfade_rem = xfade_len;
        }
    }

    #[inline]
    fn next_stage_xfade_weight(&mut self) -> (usize, Option<f32>) {
        let prev_s = self.prev_active_stages;
        if self.stage_xfade_rem == 0 {
            return (prev_s, None);
        }
        let progressed = self
            .stage_xfade_total
            .saturating_sub(self.stage_xfade_rem - 1);
        let t = (progressed as f32) / (self.stage_xfade_total.max(1) as f32);
        let w = LFO_HALF_SCALE * (1.0 - crate::fast_math::fast_cos(PI * t.clamp(0.0, 1.0)));
        self.stage_xfade_rem -= 1;
        if self.stage_xfade_rem == 0 {
            self.prev_active_stages = self.num_active_stages;
        }
        (prev_s, Some(w))
    }

    #[inline]
    fn eval_stereo_cascade(
        st_l: &mut [f32; MAX_STAGES],
        st_r: &mut [f32; MAX_STAGES],
        (mut sample_l, mut sample_r): (f32, f32),
        (g_lp_l, g_lp_r): (f32, f32),
        (prev_stages, active_stages): (usize, usize),
        xfade_opt: Option<f32>,
    ) -> (f32, f32) {
        let max_s = prev_stages.max(active_stages).clamp(MIN_STAGES, MAX_STAGES);
        let (mut prev_tap_l, mut prev_tap_r) = (sample_l, sample_r);
        let (mut new_tap_l, mut new_tap_r) = (sample_l, sample_r);
        for s in 0..max_s {
            let v_l = (sample_l - st_l[s]) * g_lp_l;
            let lp_l = v_l + st_l[s];
            st_l[s] = lp_l + v_l;
            sample_l = TPT_ALLPASS_LP_GAIN * lp_l - sample_l;

            let v_r = (sample_r - st_r[s]) * g_lp_r;
            let lp_r = v_r + st_r[s];
            st_r[s] = lp_r + v_r;
            sample_r = TPT_ALLPASS_LP_GAIN * lp_r - sample_r;
            if s + 1 == prev_stages {
                (prev_tap_l, prev_tap_r) = (sample_l, sample_r);
            }
            if s + 1 == active_stages {
                (new_tap_l, new_tap_r) = (sample_l, sample_r);
            }
        }
        if let Some(w) = xfade_opt {
            (
                prev_tap_l + w * (new_tap_l - prev_tap_l),
                prev_tap_r + w * (new_tap_r - prev_tap_r),
            )
        } else {
            (new_tap_l, new_tap_r)
        }
    }

    #[inline(always)]
    fn sync_lfo_phase(&mut self) {
        if self.lfo_phase.to_bits() != self.last_synced_lfo_phase.to_bits() {
            let frac = if self.lfo_phase.is_finite() {
                self.lfo_phase - crate::fast_math::ieee754::fast_floorf(self.lfo_phase)
            } else {
                0.0
            };
            self.lfo_phase_u64 = crate::fast_math::unit_f32_to_phase_u64(frac);
            self.lfo_phase = crate::fast_math::phase_u64_to_unit_f32(self.lfo_phase_u64);
            self.last_synced_lfo_phase = self.lfo_phase;
        }
    }

    fn update_smoothers(&mut self, sample_rate: f32) {
        if (sample_rate - self.sample_rate).abs() > 0.5 {
            self.sample_rate = sample_rate;
            retune_phaser_smoother_f32(&mut self.depth_smoother, SMOOTH_TIME_SECONDS, sample_rate);
            retune_phaser_smoother_f32(
                &mut self.feedback_smoother,
                SMOOTH_TIME_SECONDS,
                sample_rate,
            );
            retune_phaser_smoother_f32(&mut self.mix_smoother, SMOOTH_TIME_SECONDS, sample_rate);
        }
        if self.first_process {
            self.depth_smoother.set_immediate(self.depth);
            self.feedback_smoother.set_immediate(self.feedback);
            self.mix_smoother.set_immediate(self.mix);
            self.first_process = false;
        } else {
            self.depth_smoother.set_target(self.depth);
            self.feedback_smoother.set_target(self.feedback);
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: PhaserNodeInputs,
        outputs: &mut PhaserNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels.max(1);
        let sample_rate = crate::fast_math::positive_f64_to_f32(context.sample_rate).max(1.0);
        if inputs.rate.base().is_finite() {
            self.rate = inputs.rate.base().clamp(MIN_RATE_HZ, MAX_RATE_HZ);
        }
        if inputs.depth.base().is_finite() {
            self.depth = inputs.depth.base().clamp(0.0, 1.0);
        }
        if inputs.feedback.base().is_finite() {
            self.feedback = inputs.feedback.base().clamp(0.0, MAX_FEEDBACK);
        }
        if inputs.stages.base().is_finite() {
            self.stages = inputs.stages.base();
        }
        if inputs.mix.base().is_finite() {
            self.mix = inputs.mix.base().clamp(0.0, 1.0);
        }

        let was_first = self.first_process;
        self.update_smoothers(sample_rate);
        let desired_stages = (self.stages as usize).clamp(MIN_STAGES, MAX_STAGES);
        self.sync_stage_transition(desired_stages, sample_rate, was_first);

        let mut audio_in = inputs.r#in.unwrap_or_zeroed(frames, channels, pool);
        if frames == 0 {
            outputs.set_out(audio_in, pool);
            return;
        }
        self.sync_lfo_phase();
        let buf_channels = audio_in.as_raw().len() / frames;
        if buf_channels == 2 && audio_in.as_raw().len() >= frames * 2 {
            self.process_stereo_block(audio_in.as_raw_mut(), &inputs.mix, frames, sample_rate);
        } else {
            self.process_multichannel_block(
                audio_in.as_raw_mut(),
                &inputs.mix,
                frames,
                buf_channels,
                sample_rate,
            );
        }
        outputs.set_out(audio_in, pool);
    }

    fn process_stereo_block(
        &mut self,
        raw: &mut [f32],
        mix_param: &crate::graph::param::Param<'_>,
        frames: usize,
        sample_rate: f32,
    ) {
        let inv_sr = 1.0 / sample_rate;
        let max_freq = (sample_rate * MAX_SWEEP_SR_RATIO).max(MIN_SWEEP_FREQ_HZ);
        let rate_inc_u64 = crate::fast_math::SampleRatePhaseScale::from_sample_rate(sample_rate)
            .hz_to_inc_u64(self.rate);
        let max_stages = self
            .num_active_stages
            .max(self.prev_active_stages)
            .clamp(MIN_STAGES, MAX_STAGES);
        let (mut st_l, mut st_r) = ([0.0f32; MAX_STAGES], [0.0f32; MAX_STAGES]);
        for (s, filter) in self.filters.iter().take(max_stages).enumerate() {
            st_l[s] = if filter.state[0].is_finite() {
                filter.state[0]
            } else {
                0.0
            };
            st_r[s] = if filter.state[1].is_finite() {
                filter.state[1]
            } else {
                0.0
            };
        }
        let mut last_l = if self.last_output[0].is_finite() {
            self.last_output[0]
        } else {
            0.0
        };
        let mut last_r = if self.last_output[1].is_finite() {
            self.last_output[1]
        } else {
            0.0
        };
        let mut cur_phase_u64 = self.lfo_phase_u64;
        let mix_is_const = mix_param.is_constant();
        if mix_is_const {
            self.mix_smoother.set_target(self.mix);
        }
        for (i, pair) in raw[..frames * 2]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .enumerate()
        {
            if !mix_is_const && mix_param.at(i).is_finite() {
                self.mix_smoother
                    .set_target(mix_param.at(i).clamp(0.0, 1.0));
            }
            let (mix_val, depth_range, smoothed_fb) = (
                self.mix_smoother.process(),
                self.depth_smoother.process() * SWEEP_RANGE_HZ,
                self.feedback_smoother.process(),
            );
            let (prev_stages, xfade_opt) = self.next_stage_xfade_weight();
            let phase_l = crate::fast_math::phase_u64_to_unit_f32(cur_phase_u64);
            cur_phase_u64 = cur_phase_u64.wrapping_add(rate_inc_u64);
            let lfo_l = crate::fast_math::fast_sin_norm(phase_l) * LFO_HALF_SCALE + LFO_HALF_SCALE;
            let lfo_r = crate::fast_math::fast_sin_norm(phase_l + STEREO_QUADRATURE_OFFSET)
                * LFO_HALF_SCALE
                + LFO_HALF_SCALE;
            let freq_l =
                (MIN_SWEEP_FREQ_HZ + lfo_l * depth_range).clamp(MIN_SWEEP_FREQ_HZ, max_freq);
            let freq_r =
                (MIN_SWEEP_FREQ_HZ + lfo_r * depth_range).clamp(MIN_SWEEP_FREQ_HZ, max_freq);
            let a_l = crate::fast_math::fast_tan_for_filter(freq_l, inv_sr).max(0.0);
            let a_r = crate::fast_math::fast_tan_for_filter(freq_r, inv_sr).max(0.0);
            let clean_l = if pair[0].is_finite() { pair[0] } else { 0.0 };
            let clean_r = if pair[1].is_finite() { pair[1] } else { 0.0 };
            let (wet_l, wet_r) = Self::eval_stereo_cascade(
                &mut st_l,
                &mut st_r,
                (
                    clean_l + soft_clip(last_l * smoothed_fb),
                    clean_r + soft_clip(last_r * smoothed_fb),
                ),
                (a_l / (1.0 + a_l), a_r / (1.0 + a_r)),
                (prev_stages, self.num_active_stages),
                xfade_opt,
            );
            last_l = if wet_l.is_finite() { wet_l } else { 0.0 };
            last_r = if wet_r.is_finite() { wet_r } else { 0.0 };
            let dry_mix = 1.0 - mix_val;
            pair[0] = clean_l * dry_mix + last_l * mix_val;
            pair[1] = clean_r * dry_mix + last_r * mix_val;
        }
        for (s, filter) in self.filters.iter_mut().take(max_stages).enumerate() {
            filter.state[0] = if st_l[s].is_finite() { st_l[s] } else { 0.0 };
            filter.state[1] = if st_r[s].is_finite() { st_r[s] } else { 0.0 };
        }
        self.last_output[0] = last_l;
        self.last_output[1] = last_r;
        self.lfo_phase_u64 = cur_phase_u64;
        self.lfo_phase = crate::fast_math::phase_u64_to_unit_f32(cur_phase_u64);
        self.last_synced_lfo_phase = self.lfo_phase;
    }

    fn process_multichannel_block(
        &mut self,
        raw: &mut [f32],
        mix_param: &crate::graph::param::Param<'_>,
        frames: usize,
        buf_channels: usize,
        sample_rate: f32,
    ) {
        let inv_sample_rate = 1.0 / sample_rate;
        let max_freq = (sample_rate * MAX_SWEEP_SR_RATIO).max(MIN_SWEEP_FREQ_HZ);
        let sr_scale = crate::fast_math::SampleRatePhaseScale::from_sample_rate(sample_rate);
        let rate_inc_u64 = sr_scale.hz_to_inc_u64(self.rate);
        let active_ch = buf_channels.min(MAX_FILTER_CHANNELS);
        let mut cur_phase_u64 = self.lfo_phase_u64;

        for i in 0..frames {
            let m = mix_param.at(i);
            if m.is_finite() {
                self.mix_smoother.set_target(m.clamp(0.0, 1.0));
            }
            let mix_val = self.mix_smoother.process();
            let smoothed_depth = self.depth_smoother.process();
            let smoothed_fb = self.feedback_smoother.process();
            let (prev_stages, xfade_opt) = self.next_stage_xfade_weight();
            let max_stages = self
                .num_active_stages
                .max(prev_stages)
                .clamp(MIN_STAGES, MAX_STAGES);
            let cur_phase = crate::fast_math::phase_u64_to_unit_f32(cur_phase_u64);
            cur_phase_u64 = cur_phase_u64.wrapping_add(rate_inc_u64);

            for ch in 0..active_ch {
                let ch_phase = cur_phase + ((ch & 1) as f32) * STEREO_QUADRATURE_OFFSET;
                let lfo_val = crate::fast_math::fast_sin(ch_phase * 2.0 * PI) * LFO_HALF_SCALE
                    + LFO_HALF_SCALE;
                let freq = (MIN_SWEEP_FREQ_HZ + lfo_val * smoothed_depth * SWEEP_RANGE_HZ)
                    .clamp(MIN_SWEEP_FREQ_HZ, max_freq);
                let a = crate::fast_math::fast_tan_for_filter(freq, inv_sample_rate).max(0.0);
                let g_lp = a / (1.0 + a);

                let idx = i * buf_channels + ch;
                let clean_in = if raw[idx].is_finite() { raw[idx] } else { 0.0 };
                let mut sample = clean_in + soft_clip(self.last_output[ch] * smoothed_fb);
                let (mut prev_tap, mut new_tap) = (sample, sample);
                for (s, filter) in self.filters.iter_mut().take(max_stages).enumerate() {
                    sample = filter.process(sample, g_lp, ch);
                    if s + 1 == prev_stages {
                        prev_tap = sample;
                    }
                    if s + 1 == self.num_active_stages {
                        new_tap = sample;
                    }
                }
                let wet = if let Some(w) = xfade_opt {
                    prev_tap + w * (new_tap - prev_tap)
                } else {
                    new_tap
                };
                self.last_output[ch] = if wet.is_finite() { wet } else { 0.0 };
                raw[idx] = clean_in * (1.0 - mix_val) + self.last_output[ch] * mix_val;
            }
            for ch in active_ch..buf_channels {
                let idx = i * buf_channels + ch;
                let ref_ch = ch % active_ch.max(1);
                raw[idx] = raw[i * buf_channels + ref_ch];
            }
        }
        self.lfo_phase_u64 = cur_phase_u64;
        self.lfo_phase = crate::fast_math::phase_u64_to_unit_f32(cur_phase_u64);
        self.last_synced_lfo_phase = self.lfo_phase;
    }
}

crate::impl_node_state!(PhaserState, "Phaser", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        let Some(v) = value.as_control() else {
            return;
        };
        if !v.is_finite() {
            return;
        }
        match name {
            "rate" => self.rate = v.clamp(MIN_RATE_HZ, MAX_RATE_HZ),
            "depth" => self.depth = v.clamp(0.0, 1.0),
            "feedback" => self.feedback = v.clamp(0.0, MAX_FEEDBACK),
            "stages" => self.stages = (v as usize).clamp(MIN_STAGES, MAX_STAGES) as u32,
            "mix" => self.mix = v.clamp(0.0, 1.0),
            _ => {}
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        match name {
            "rate" => Some(DataValue::Control(self.rate)),
            "depth" => Some(DataValue::Control(self.depth)),
            "feedback" => Some(DataValue::Control(self.feedback)),
            "stages" => Some(DataValue::Control(self.stages as f32)),
            "mix" => Some(DataValue::Control(self.mix)),
            _ => None,
        }
    }
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    fn make_ctx() -> ProcessContext<'static> {
        ProcessContext {
            channels: 2,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        }
    }

    #[test]
    fn test_phaser_tail_samples_nonzero() {
        let node = PhaserNode::default();
        let tail = node.tail_samples_impl();
        assert!(
            tail > 0,
            "Phaser with feedback=0.5 should report nonzero tail, got {tail}"
        );
    }

    #[test]
    fn test_phaser_tail_samples_zero_feedback() {
        let node = PhaserNode {
            feedback: 0.0,
            ..PhaserNode::default()
        };
        let tail = node.tail_samples_impl();
        // With zero feedback, tail equals the number of active filter stages
        assert_eq!(
            tail, node.num_active_stages as u32,
            "Zero-feedback tail should equal stage count"
        );
    }

    #[test]
    fn test_phaser_reset_clears_state() {
        let mut init_last = [0.0; MAX_FILTER_CHANNELS];
        init_last[0] = 0.42;
        init_last[1] = -0.31;
        let mut node = PhaserNode {
            lfo_phase: 0.75,
            last_output: init_last,
            ..PhaserNode::default()
        };
        for filter in &mut node.filters {
            filter.state[0] = 0.9;
            filter.state[1] = -0.8;
        }

        node.reset_impl();

        assert_eq!(node.lfo_phase, 0.0, "LFO phase should be reset");
        assert_eq!(
            node.last_output, [0.0; MAX_FILTER_CHANNELS],
            "Last output should be zeroed"
        );
        for (i, filter) in node.filters.iter().enumerate() {
            assert_eq!(
                filter.state, [0.0; MAX_FILTER_CHANNELS],
                "Filter {i} state should be zeroed"
            );
        }
    }

    #[test]
    fn test_phaser_reset_preserves_parameters() {
        let mut node = PhaserNode {
            rate: 2.5,
            depth: 0.8,
            feedback: 0.7,
            stages: 6.0,
            ..PhaserNode::default()
        };

        node.reset_impl();

        assert_eq!(node.rate, 2.5);
        assert_eq!(node.depth, 0.8);
        assert_eq!(node.feedback, 0.7);
        assert_eq!(node.stages, 6.0);
    }

    #[test]
    fn test_phaser_silence_in_silence_out() {
        let mut node = PhaserNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = make_ctx();

        let in_buf = pool.get_audio_buffer_zeroed(64, 2);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5), // rate
            DataValue::Control(0.5), // depth
            DataValue::Control(0.5), // feedback
            DataValue::Control(4.0), // stages
        ]);

        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };

        let raw = out_buf.as_raw();
        let max_abs = raw.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(
            max_abs < 1e-6,
            "Silence in should produce silence out, max sample = {max_abs}"
        );
    }

    #[test]
    fn test_phaser_basic_processing() {
        let mut node = PhaserNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = make_ctx();

        let mut in_buf = pool.get_audio_buffer_zeroed(64, 2);
        // Fill with a sine-like signal
        let raw = in_buf.as_raw_mut();
        for i in 0..64 {
            let val = (i as f32 / 64.0 * core::f32::consts::TAU).sin() * 0.5;
            raw[i * 2] = val;
            raw[i * 2 + 1] = val;
        }

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(1.0), // rate
            DataValue::Control(0.5), // depth
            DataValue::Control(0.5), // feedback
            DataValue::Control(4.0), // stages
        ]);

        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };

        let raw = out_buf.as_raw();
        // Output should not be all zeros (signal was present)
        let has_nonzero = raw.iter().any(|&s| s.abs() > 1e-6);
        assert!(has_nonzero, "Phaser should produce non-zero output");

        // All samples should be finite
        assert!(
            raw.iter().all(|s| s.is_finite()),
            "All phaser output samples must be finite"
        );
    }

    #[test]
    fn test_phaser_max_feedback_no_blowup() {
        let mut node = PhaserNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = make_ctx();

        // Process many blocks with near-max feedback to test stability
        for _ in 0..20 {
            let mut in_buf = pool.get_audio_buffer_zeroed(64, 2);
            let raw = in_buf.as_raw_mut();
            for i in 0..64 {
                let val = (i as f32 / 64.0 * core::f32::consts::TAU).sin() * 0.5;
                raw[i * 2] = val;
                raw[i * 2 + 1] = val;
            }

            let input_batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(1.0),  // rate
                DataValue::Control(1.0),  // depth max
                DataValue::Control(0.99), // feedback at max
                DataValue::Control(12.0), // max stages
            ]);

            let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio buffer");
            };

            for &sample in out_buf.as_raw() {
                assert!(
                    sample.is_finite(),
                    "Phaser with max feedback should produce finite output, got {sample}"
                );
            }
        }
    }

    #[test]
    fn test_phaser_zero_length_buffer() {
        // Verify zero-length buffers are handled gracefully (no panic).
        let mut node = PhaserNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = make_ctx();

        let in_buf = pool.get_audio_buffer_zeroed(0, 2);
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(4.0),
        ]);

        // Should not panic — zero-length buffers are a valid edge case.
        let _out = node.process_buffer(input_batch, 0, &mut pool, &ctx);
    }

    #[test]
    fn test_phaser_max_stages_stability() {
        let mut node = PhaserNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = make_ctx();

        let mut in_buf = pool.get_audio_buffer_zeroed(128, 2);
        let raw = in_buf.as_raw_mut();
        for i in 0..128 {
            let val = (i as f32 / 128.0 * core::f32::consts::TAU * 3.0).sin() * 0.8;
            raw[i * 2] = val;
            raw[i * 2 + 1] = val;
        }

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(5.0),  // rate high
            DataValue::Control(1.0),  // depth max
            DataValue::Control(0.9),  // feedback high
            DataValue::Control(12.0), // max stages
        ]);

        let out = node.process_buffer(input_batch, 128, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };

        for &sample in out_buf.as_raw() {
            assert!(
                sample.is_finite(),
                "Phaser with max stages should produce finite output, got {sample}"
            );
        }
    }

    #[test]
    fn test_phaser_high_sample_count_stability() {
        let mut node = PhaserNode::default();
        let mut pool = AudioBufferPool::new();
        pool.set_expansion_policy(true);
        let ctx = make_ctx();

        let mut in_buf = pool.get_audio_buffer_zeroed(4096, 2);
        let raw = in_buf.as_raw_mut();
        for i in 0..4096 {
            let val = (i as f32 / 44100.0 * core::f32::consts::TAU * 440.0).sin() * 0.5;
            raw[i * 2] = val;
            raw[i * 2 + 1] = val;
        }

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(2.0),  // rate
            DataValue::Control(0.8),  // depth
            DataValue::Control(0.95), // feedback high
            DataValue::Control(8.0),  // stages
        ]);

        let out = node.process_buffer(input_batch, 4096, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };

        for &sample in out_buf.as_raw() {
            assert!(
                sample.is_finite(),
                "Phaser with high sample count should produce finite output, got {sample}"
            );
        }
    }

    #[test]
    fn test_phaser_mix_control() {
        let mut node = PhaserNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = make_ctx();

        let mut in_buf = pool.get_audio_buffer_zeroed(64, 2);
        for s in in_buf.as_raw_mut() {
            *s = 0.5;
        }

        // Test mix = 0.0 (100% dry)
        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(4.0),
            DataValue::Control(0.0), // mix = 0.0 (dry)
        ]);
        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };
        for &sample in out_buf.as_raw() {
            assert!(
                (sample - 0.5).abs() < 1e-5,
                "Mix=0.0 should produce dry signal 0.5, got {sample}"
            );
        }
    }

    #[test]
    fn test_phaser_dc_input_free_of_lfo_modulation_artifacts() {
        let mut node = PhaserNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = make_ctx();

        for block in 0..8 {
            let mut in_buf = pool.get_audio_buffer_zeroed(128, 2);
            for s in in_buf.as_raw_mut() {
                *s = 0.5;
            }
            let input_batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(5.0),
                DataValue::Control(1.0),
                DataValue::Control(0.0),
                DataValue::Control(8.0),
                DataValue::Control(1.0),
            ]);
            let out = node.process_buffer(input_batch, 128, &mut pool, &ctx);
            if block >= 4 {
                let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                    panic!("Expected audio buffer");
                };
                for &sample in out_buf.as_raw() {
                    assert!(
                        (sample - 0.5).abs() < 1e-4,
                        "TPT all-pass phaser must not inject LFO ripple into steady DC input, got {sample}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_phaser_stereo_quadrature_width_and_coherence() {
        let mut node = PhaserNode::default();
        let mut pool = AudioBufferPool::new();
        pool.set_expansion_policy(true);
        let ctx = make_ctx();
        let frames = 4096;

        let mut in_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let raw_in = in_buf.as_raw_mut();
        for i in 0..frames {
            let t = i as f32 / 44_100.0;
            let val = (t * 440.0 * core::f32::consts::TAU).sin() * 0.5
                + (t * 880.0 * core::f32::consts::TAU).sin() * 0.25;
            raw_in[i * 2] = val;
            raw_in[i * 2 + 1] = val;
        }

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.8),
            DataValue::Control(0.8),
            DataValue::Control(0.5),
            DataValue::Control(6.0),
            DataValue::Control(0.5),
        ]);
        let out = node.process_buffer(input_batch, frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };
        let raw = out_buf.as_raw();

        let mut side_sq = 0.0_f64;
        let mut dot_lr = 0.0_f64;
        let mut energy_l = 0.0_f64;
        let mut energy_r = 0.0_f64;
        for i in 512..frames {
            let l = f64::from(raw[i * 2]);
            let r = f64::from(raw[i * 2 + 1]);
            let side = 0.5 * (l - r);
            side_sq += side * side;
            dot_lr += l * r;
            energy_l += l * l;
            energy_r += r * r;
        }
        let side_rms = (side_sq / (frames - 512) as f64).sqrt();
        let corr = dot_lr / (energy_l * energy_r).sqrt().max(1e-12);
        assert!(
            side_rms > 0.01,
            "Stereo phaser must generate stereo width from quadrature LFO, got side_rms={side_rms}"
        );
        assert!(
            corr > 0.15,
            "Stereo phaser must maintain stereo phase correlation > 0.15, got corr={corr}"
        );
    }

    #[test]
    fn test_phaser_parameter_step_click_free() {
        let mut node = PhaserNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = make_ctx();
        let frames = 128;
        let mut phase = 0.0_f32;
        let phase_inc = 220.0 * core::f32::consts::TAU / 44_100.0;
        let mut prev_l = 0.0_f32;
        let mut max_step = 0.0_f32;

        for block in 0..6 {
            let mut in_buf = pool.get_audio_buffer_zeroed(frames, 2);
            let raw_in = in_buf.as_raw_mut();
            for i in 0..frames {
                let val = phase.sin() * 0.5;
                phase = (phase + phase_inc) % core::f32::consts::TAU;
                raw_in[i * 2] = val;
                raw_in[i * 2 + 1] = val;
            }
            let (depth, mix) = if block < 3 { (0.0, 0.0) } else { (1.0, 1.0) };
            let input_batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(1.0),
                DataValue::Control(depth),
                DataValue::Control(0.6),
                DataValue::Control(6.0),
                DataValue::Control(mix),
            ]);
            let out = node.process_buffer(input_batch, frames, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio buffer");
            };
            for i in 0..frames {
                let cur_l = out_buf.as_raw()[i * 2];
                if block > 0 || i > 0 {
                    max_step = max_step.max((cur_l - prev_l).abs());
                }
                prev_l = cur_l;
            }
        }
        assert!(
            max_step < 0.15,
            "Abrupt depth/mix step in PhaserNode must be smoothed without clicks, max_step={max_step}"
        );
    }

    #[test]
    fn test_phaser_bakes_input_lazy_gain() {
        let mut node = PhaserNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = make_ctx();

        let mut in_buf = pool.get_audio_buffer_zeroed(64, 2);
        in_buf.as_raw_mut().fill(1.0);
        in_buf.set_gain(0.25);

        let input_batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.0),
            DataValue::Control(4.0),
            DataValue::Control(0.0), // 100% dry
        ]);
        let out = node.process_buffer(input_batch, 64, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio buffer");
        };
        for (i, &sample) in out_buf.as_raw().iter().enumerate() {
            assert!(
                (sample - 0.25).abs() < 1e-5,
                "PhaserNode must bake lazy input gain (expected 0.25 at {i}, got {sample})"
            );
        }
        out.return_to_pool(&mut pool);
    }
}
