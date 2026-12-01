use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    dsp::filter::BUTTERWORTH_Q,
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext, parameter::GraphParameterSmoother},
};

const MIN_FREQ_HZ: f32 = 10.0;
const MAX_FREQ_NYQUIST_FRACTION: f32 = 0.49;
const MIN_SVF_Q: f32 = 0.25;
const MAX_SVF_Q: f32 = 20.0;
const SVF_SETTLED_EPSILON: f32 = 1.0e-9;
const SVF_DENORMAL_FLOOR: f32 = 1.0e-20;
const GLIDE_SUBBLOCK_FRAMES: usize = 8;
const FILTER_SMOOTHING_TIME_MS: f32 = 5.0;
const TWO_STAGE_SLOPE_THRESHOLD: f32 = 18.0;

/// Internal state for a single TPT State Variable Filter (SVF) section per channel.
#[derive(Debug, Default, Clone, Copy)]
pub struct SvfSectionState {
    ic1eq: f32,
    ic2eq: f32,
}

#[derive(Debug, Clone, Copy)]
struct SvfSectionCoeffs {
    a1: f32,
    a2: f32,
    a3: f32,
    k: f32,
}

impl SvfSectionCoeffs {
    #[inline]
    #[must_use]
    fn from_g_and_q(g: f32, q: f32) -> Self {
        let k = 1.0 / q.clamp(MIN_SVF_Q, MAX_SVF_Q);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        Self { a1, a2, a3, k }
    }

    /// Computes Stage-1 (`q`) and Stage-2 (`min(q, BUTTERWORTH_Q)`) SVF coefficients sharing a single `tan` evaluation.
    #[inline]
    #[must_use]
    fn calculate_pair(freq: f32, q: f32, sample_rate: f32) -> (Self, Self) {
        let sr = sample_rate.max(1.0);
        let max_freq = MAX_FREQ_NYQUIST_FRACTION * sr;
        let finite_freq = if freq.is_finite() { freq } else { max_freq };
        let clamped_freq = finite_freq.clamp(MIN_FREQ_HZ, max_freq);
        let g = crate::fast_math::fast_tan_for_filter(clamped_freq, 1.0 / sr);
        let q_stage1 = if q.is_finite() {
            q.clamp(MIN_SVF_Q, MAX_SVF_Q)
        } else {
            BUTTERWORTH_Q
        };
        let q_stage2 = if q_stage1 > BUTTERWORTH_Q {
            BUTTERWORTH_Q
        } else {
            q_stage1
        };
        (
            Self::from_g_and_q(g, q_stage1),
            Self::from_g_and_q(g, q_stage2),
        )
    }

    #[inline]
    fn process_high_pass(&self, s: f32, state: &mut SvfSectionState) -> f32 {
        let x = if s.is_finite() { s } else { 0.0 };
        let v3 = x - state.ic2eq;
        let v1 = self.a1 * state.ic1eq + self.a2 * v3;
        let v2 = state.ic2eq + self.a2 * state.ic1eq + self.a3 * v3;
        let ic1 = 2.0 * v1 - state.ic1eq;
        state.ic1eq = if !ic1.is_finite() || ic1.abs() < SVF_DENORMAL_FLOOR {
            0.0
        } else {
            ic1
        };
        let ic2 = 2.0 * v2 - state.ic2eq;
        state.ic2eq = if !ic2.is_finite() || ic2.abs() < SVF_DENORMAL_FLOOR {
            0.0
        } else {
            ic2
        };
        let hp = x - self.k * v1 - v2;
        if hp.is_finite() { hp } else { 0.0 }
    }

    #[inline]
    fn process_low_pass(&self, s: f32, state: &mut SvfSectionState) -> f32 {
        let x = if s.is_finite() { s } else { 0.0 };
        let v3 = x - state.ic2eq;
        let v1 = self.a1 * state.ic1eq + self.a2 * v3;
        let v2 = state.ic2eq + self.a2 * state.ic1eq + self.a3 * v3;
        let ic1 = 2.0 * v1 - state.ic1eq;
        state.ic1eq = if !ic1.is_finite() || ic1.abs() < SVF_DENORMAL_FLOOR {
            0.0
        } else {
            ic1
        };
        let ic2 = 2.0 * v2 - state.ic2eq;
        state.ic2eq = if !ic2.is_finite() || ic2.abs() < SVF_DENORMAL_FLOOR {
            0.0
        } else {
            ic2
        };
        if v2.is_finite() { v2 } else { 0.0 }
    }

    #[inline(always)]
    fn step_high_pass_fast(&self, s: f32, state: &mut SvfSectionState) -> f32 {
        let x = if s.is_finite() { s } else { 0.0 };
        let v3 = x - state.ic2eq;
        let v1 = self.a1 * state.ic1eq + self.a2 * v3;
        let v2 = state.ic2eq + self.a2 * state.ic1eq + self.a3 * v3;
        let ic1 = 2.0 * v1 - state.ic1eq;
        let ic2 = 2.0 * v2 - state.ic2eq;
        state.ic1eq = if ic1.is_finite() { ic1 } else { 0.0 };
        state.ic2eq = if ic2.is_finite() { ic2 } else { 0.0 };
        let hp = x - self.k * v1 - v2;
        if hp.is_finite() { hp } else { 0.0 }
    }

    #[inline(always)]
    fn step_low_pass_fast(&self, s: f32, state: &mut SvfSectionState) -> f32 {
        let x = if s.is_finite() { s } else { 0.0 };
        let v3 = x - state.ic2eq;
        let v1 = self.a1 * state.ic1eq + self.a2 * v3;
        let v2 = state.ic2eq + self.a2 * state.ic1eq + self.a3 * v3;
        let ic1 = 2.0 * v1 - state.ic1eq;
        let ic2 = 2.0 * v2 - state.ic2eq;
        state.ic1eq = if ic1.is_finite() { ic1 } else { 0.0 };
        state.ic2eq = if ic2.is_finite() { ic2 } else { 0.0 };
        if v2.is_finite() { v2 } else { 0.0 }
    }
}

#[inline(always)]
fn flush_svf_state(st: &mut SvfSectionState) {
    if !st.ic1eq.is_finite() || st.ic1eq.abs() < SVF_DENORMAL_FLOOR {
        st.ic1eq = 0.0;
    }
    if !st.ic2eq.is_finite() || st.ic2eq.abs() < SVF_DENORMAL_FLOOR {
        st.ic2eq = 0.0;
    }
}

#[inline]
fn states_are_settled(states: &[SvfSectionState], count: usize) -> bool {
    states
        .iter()
        .take(count)
        .all(|st| st.ic1eq.abs() < SVF_SETTLED_EPSILON && st.ic2eq.abs() < SVF_SETTLED_EPSILON)
}

#[inline]
#[must_use]
fn step_smoother_midpoint(sm: &mut GraphParameterSmoother, sub_len: usize) -> f32 {
    let first = sm.next_value();
    let mut last = first;
    for _ in 1..sub_len {
        last = sm.next_value();
    }
    f32::midpoint(first, last)
}

/// Zero-Delay Feedback (TPT SVF) High-Pass Filter node with selectable 12/24 dB/oct slope.
#[audio_node]
#[node(name = "HighPass", doc = "docs/modules/eq.md")]
#[inputs(
    r#in(Audio, required, doc = "Audio In"),
    cutoff(
        Control,
        Audio,
        default = 120.0,
        min = 10.0,
        max = 20000.0,
        unit = "Hz",
        label = "Cutoff",
        doc = "High-pass cutoff frequency (Hz)"
    ),
    resonance(
        Control,
        Audio,
        default = 0.707,
        min = 0.5,
        max = 10.0,
        label = "Q",
        doc = "Resonance / Q factor (0.707 = Butterworth)"
    ),
    slope(
        Control,
        default = 24.0,
        min = 12.0,
        max = 24.0,
        label = "Slope",
        doc = "Slope in dB/octave (12 or 24)"
    ),
    bypass(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        boolean,
        doc = "Bypass filter"
    )
)]
#[outputs(out(Audio, required, doc = "Audio Out"))]
#[derive(Debug)]
pub struct HighPassNode {
    pub cutoff: f32,
    pub resonance: f32,
    pub slope: f32,
    pub bypass: f32,
    pub state: Vec<SvfSectionState>,
    pub cutoff_smoother: GraphParameterSmoother,
    pub resonance_smoother: GraphParameterSmoother,
    pub initialized: bool,
}

impl Default for HighPassNode {
    fn default() -> Self {
        Self {
            cutoff: 120.0,
            resonance: 0.707,
            slope: 24.0,
            bypass: 0.0,
            state: vec![SvfSectionState::default(); 4],
            cutoff_smoother: GraphParameterSmoother::new(120.0),
            resonance_smoother: GraphParameterSmoother::new(0.707),
            initialized: false,
        }
    }
}

impl HighPassNode {
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub fn reset_impl(&mut self) {
        for s in &mut self.state {
            *s = SvfSectionState::default();
        }
        self.cutoff_smoother.reset(self.cutoff);
        self.resonance_smoother.reset(self.resonance);
        self.initialized = false;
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
        0
    }

    pub(crate) fn process(
        &mut self,
        inputs: HighPassNodeInputs,
        outputs: &mut HighPassNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);

        if self.state.len() < channels * 2 {
            self.state.resize(channels * 2, SvfSectionState::default());
        }

        self.cutoff = inputs.cutoff.base();
        self.resonance = inputs.resonance.base();
        self.slope = inputs.slope.base();
        self.bypass = inputs.bypass.base();

        let mut audio_in = inputs.r#in.unwrap_or_zeroed(frames, channels, pool);
        if self.bypass > 0.5 {
            outputs.set_out(audio_in, pool);
            return;
        }

        let sr = sample_rate.max(1.0);
        self.cutoff_smoother
            .set_smoothing_time_ms(FILTER_SMOOTHING_TIME_MS, sr);
        self.resonance_smoother
            .set_smoothing_time_ms(FILTER_SMOOTHING_TIME_MS, sr);
        if self.initialized {
            self.cutoff_smoother.set_target(self.cutoff);
            self.resonance_smoother.set_target(self.resonance);
        } else {
            self.cutoff_smoother.reset(self.cutoff);
            self.resonance_smoother.reset(self.resonance);
            self.initialized = true;
        }

        let two_stage = self.slope >= TWO_STAGE_SLOPE_THRESHOLD;
        let cutoff_const = inputs.cutoff.is_constant();
        let res_const = inputs.resonance.is_constant();
        let settled = cutoff_const
            && res_const
            && self.cutoff_smoother.is_settled()
            && self.resonance_smoother.is_settled();

        let safe_frames = frames.min(audio_in.as_raw().len() / channels.max(1));
        if audio_in.is_silent() && states_are_settled(&self.state, channels * 2) {
            self.state[..channels * 2].fill(SvfSectionState::default());
            if !settled {
                let mut cur_fc = self.cutoff_smoother.current_value;
                let mut cur_q = self.resonance_smoother.current_value;
                for i in 0..safe_frames {
                    if cutoff_const {
                        cur_fc = self.cutoff_smoother.next_value();
                    } else {
                        cur_fc = inputs.cutoff.at(i);
                        self.cutoff_smoother.reset(cur_fc);
                    }
                    if res_const {
                        cur_q = self.resonance_smoother.next_value();
                    } else {
                        cur_q = inputs.resonance.at(i);
                        self.resonance_smoother.reset(cur_q);
                    }
                }
                self.cutoff_smoother.current_value = cur_fc;
                self.resonance_smoother.current_value = cur_q;
                if !cutoff_const {
                    self.cutoff = cur_fc;
                }
                if !res_const {
                    self.resonance = cur_q;
                }
            }
            outputs.set_out(audio_in, pool);
            return;
        }

        let raw = audio_in.as_raw_mut();
        if settled {
            let q_val = self.resonance_smoother.current_value;
            let (coeffs1, coeffs2) = SvfSectionCoeffs::calculate_pair(
                self.cutoff_smoother.current_value,
                q_val,
                sample_rate,
            );
            if channels == 2 && raw.len() >= safe_frames * 2 {
                let mut st0_l = self.state[0];
                let mut st1_l = self.state[1];
                let mut st0_r = self.state[2];
                let mut st1_r = self.state[3];
                if two_stage {
                    for pair in raw[..safe_frames * 2].as_chunks_mut::<2>().0 {
                        let l = coeffs1.step_high_pass_fast(pair[0], &mut st0_l);
                        let r = coeffs1.step_high_pass_fast(pair[1], &mut st0_r);
                        pair[0] = coeffs2.step_high_pass_fast(l, &mut st1_l);
                        pair[1] = coeffs2.step_high_pass_fast(r, &mut st1_r);
                    }
                } else {
                    for pair in raw[..safe_frames * 2].as_chunks_mut::<2>().0 {
                        pair[0] = coeffs1.step_high_pass_fast(pair[0], &mut st0_l);
                        pair[1] = coeffs1.step_high_pass_fast(pair[1], &mut st0_r);
                    }
                }
                flush_svf_state(&mut st0_l);
                flush_svf_state(&mut st1_l);
                flush_svf_state(&mut st0_r);
                flush_svf_state(&mut st1_r);
                self.state[0] = st0_l;
                self.state[1] = st1_l;
                self.state[2] = st0_r;
                self.state[3] = st1_r;
            } else {
                for i in 0..safe_frames {
                    for ch in 0..channels {
                        let idx = i * channels + ch;
                        let mut s = coeffs1.process_high_pass(raw[idx], &mut self.state[ch * 2]);
                        if two_stage {
                            s = coeffs2.process_high_pass(s, &mut self.state[ch * 2 + 1]);
                        }
                        raw[idx] = s;
                    }
                }
            }
        } else {
            let max_sub = if cutoff_const && res_const {
                GLIDE_SUBBLOCK_FRAMES
            } else {
                1
            };
            let mut start = 0usize;
            while start < safe_frames {
                let sub_len = max_sub.min(safe_frames - start);
                let fc = if cutoff_const {
                    step_smoother_midpoint(&mut self.cutoff_smoother, sub_len)
                } else {
                    let v0 = inputs.cutoff.at(start);
                    let v_last = inputs.cutoff.at(start + sub_len - 1);
                    self.cutoff_smoother.reset(v_last);
                    v0
                };
                let q_val = if res_const {
                    step_smoother_midpoint(&mut self.resonance_smoother, sub_len)
                } else {
                    let v0 = inputs.resonance.at(start);
                    let v_last = inputs.resonance.at(start + sub_len - 1);
                    self.resonance_smoother.reset(v_last);
                    v0
                };
                let (coeffs1, coeffs2) = SvfSectionCoeffs::calculate_pair(fc, q_val, sample_rate);
                for i in start..start + sub_len {
                    for ch in 0..channels {
                        let idx = i * channels + ch;
                        let mut s = coeffs1.process_high_pass(raw[idx], &mut self.state[ch * 2]);
                        if two_stage {
                            s = coeffs2.process_high_pass(s, &mut self.state[ch * 2 + 1]);
                        }
                        raw[idx] = s;
                    }
                }
                start += sub_len;
            }
            if !cutoff_const {
                self.cutoff = self.cutoff_smoother.current_value;
            }
            if !res_const {
                self.resonance = self.resonance_smoother.current_value;
            }
        }

        outputs.set_out(audio_in, pool);
    }
}

/// Zero-Delay Feedback (TPT SVF) Low-Pass Filter node with selectable 12/24 dB/oct slope.
#[audio_node]
#[node(name = "LowPass", doc = "docs/modules/eq.md")]
#[inputs(
    r#in(Audio, required, doc = "Audio In"),
    cutoff(
        Control,
        Audio,
        default = 2000.0,
        min = 20.0,
        max = 20000.0,
        unit = "Hz",
        label = "Cutoff",
        doc = "Low-pass cutoff frequency (Hz)"
    ),
    resonance(
        Control,
        Audio,
        default = 0.707,
        min = 0.5,
        max = 10.0,
        label = "Q",
        doc = "Resonance / Q factor (0.707 = Butterworth)"
    ),
    slope(
        Control,
        default = 24.0,
        min = 12.0,
        max = 24.0,
        label = "Slope",
        doc = "Slope in dB/octave (12 or 24)"
    ),
    bypass(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        boolean,
        doc = "Bypass filter"
    )
)]
#[outputs(out(Audio, required, doc = "Audio Out"))]
#[derive(Debug)]
pub struct LowPassNode {
    pub cutoff: f32,
    pub resonance: f32,
    pub slope: f32,
    pub bypass: f32,
    pub state: Vec<SvfSectionState>,
    pub cutoff_smoother: GraphParameterSmoother,
    pub resonance_smoother: GraphParameterSmoother,
    pub initialized: bool,
}

impl Default for LowPassNode {
    fn default() -> Self {
        Self {
            cutoff: 2000.0,
            resonance: 0.707,
            slope: 24.0,
            bypass: 0.0,
            state: vec![SvfSectionState::default(); 4],
            cutoff_smoother: GraphParameterSmoother::new(2000.0),
            resonance_smoother: GraphParameterSmoother::new(0.707),
            initialized: false,
        }
    }
}

impl LowPassNode {
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub fn reset_impl(&mut self) {
        for s in &mut self.state {
            *s = SvfSectionState::default();
        }
        self.cutoff_smoother.reset(self.cutoff);
        self.resonance_smoother.reset(self.resonance);
        self.initialized = false;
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
        0
    }

    pub(crate) fn process(
        &mut self,
        inputs: LowPassNodeInputs,
        outputs: &mut LowPassNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);

        if self.state.len() < channels * 2 {
            self.state.resize(channels * 2, SvfSectionState::default());
        }

        self.cutoff = inputs.cutoff.base();
        self.resonance = inputs.resonance.base();
        self.slope = inputs.slope.base();
        self.bypass = inputs.bypass.base();

        let mut audio_in = inputs.r#in.unwrap_or_zeroed(frames, channels, pool);
        if self.bypass > 0.5 {
            outputs.set_out(audio_in, pool);
            return;
        }

        let sr = sample_rate.max(1.0);
        self.cutoff_smoother
            .set_smoothing_time_ms(FILTER_SMOOTHING_TIME_MS, sr);
        self.resonance_smoother
            .set_smoothing_time_ms(FILTER_SMOOTHING_TIME_MS, sr);
        if self.initialized {
            self.cutoff_smoother.set_target(self.cutoff);
            self.resonance_smoother.set_target(self.resonance);
        } else {
            self.cutoff_smoother.reset(self.cutoff);
            self.resonance_smoother.reset(self.resonance);
            self.initialized = true;
        }

        let two_stage = self.slope >= TWO_STAGE_SLOPE_THRESHOLD;
        let cutoff_const = inputs.cutoff.is_constant();
        let res_const = inputs.resonance.is_constant();
        let settled = cutoff_const
            && res_const
            && self.cutoff_smoother.is_settled()
            && self.resonance_smoother.is_settled();

        let safe_frames = frames.min(audio_in.as_raw().len() / channels.max(1));
        if audio_in.is_silent() && states_are_settled(&self.state, channels * 2) {
            self.state[..channels * 2].fill(SvfSectionState::default());
            if !settled {
                let mut cur_fc = self.cutoff_smoother.current_value;
                let mut cur_q = self.resonance_smoother.current_value;
                for i in 0..safe_frames {
                    if cutoff_const {
                        cur_fc = self.cutoff_smoother.next_value();
                    } else {
                        cur_fc = inputs.cutoff.at(i);
                        self.cutoff_smoother.reset(cur_fc);
                    }
                    if res_const {
                        cur_q = self.resonance_smoother.next_value();
                    } else {
                        cur_q = inputs.resonance.at(i);
                        self.resonance_smoother.reset(cur_q);
                    }
                }
                self.cutoff_smoother.current_value = cur_fc;
                self.resonance_smoother.current_value = cur_q;
                if !cutoff_const {
                    self.cutoff = cur_fc;
                }
                if !res_const {
                    self.resonance = cur_q;
                }
            }
            outputs.set_out(audio_in, pool);
            return;
        }

        let raw = audio_in.as_raw_mut();
        if settled {
            let q_val = self.resonance_smoother.current_value;
            let (coeffs1, coeffs2) = SvfSectionCoeffs::calculate_pair(
                self.cutoff_smoother.current_value,
                q_val,
                sample_rate,
            );
            if channels == 2 && raw.len() >= safe_frames * 2 {
                let mut st0_l = self.state[0];
                let mut st1_l = self.state[1];
                let mut st0_r = self.state[2];
                let mut st1_r = self.state[3];
                if two_stage {
                    for pair in raw[..safe_frames * 2].as_chunks_mut::<2>().0 {
                        let l = coeffs1.step_low_pass_fast(pair[0], &mut st0_l);
                        let r = coeffs1.step_low_pass_fast(pair[1], &mut st0_r);
                        pair[0] = coeffs2.step_low_pass_fast(l, &mut st1_l);
                        pair[1] = coeffs2.step_low_pass_fast(r, &mut st1_r);
                    }
                } else {
                    for pair in raw[..safe_frames * 2].as_chunks_mut::<2>().0 {
                        pair[0] = coeffs1.step_low_pass_fast(pair[0], &mut st0_l);
                        pair[1] = coeffs1.step_low_pass_fast(pair[1], &mut st0_r);
                    }
                }
                flush_svf_state(&mut st0_l);
                flush_svf_state(&mut st1_l);
                flush_svf_state(&mut st0_r);
                flush_svf_state(&mut st1_r);
                self.state[0] = st0_l;
                self.state[1] = st1_l;
                self.state[2] = st0_r;
                self.state[3] = st1_r;
            } else {
                for i in 0..safe_frames {
                    for ch in 0..channels {
                        let idx = i * channels + ch;
                        let mut s = coeffs1.process_low_pass(raw[idx], &mut self.state[ch * 2]);
                        if two_stage {
                            s = coeffs2.process_low_pass(s, &mut self.state[ch * 2 + 1]);
                        }
                        raw[idx] = s;
                    }
                }
            }
        } else {
            let max_sub = if cutoff_const && res_const {
                GLIDE_SUBBLOCK_FRAMES
            } else {
                1
            };
            let mut start = 0usize;
            while start < safe_frames {
                let sub_len = max_sub.min(safe_frames - start);
                let fc = if cutoff_const {
                    step_smoother_midpoint(&mut self.cutoff_smoother, sub_len)
                } else {
                    let v0 = inputs.cutoff.at(start);
                    let v_last = inputs.cutoff.at(start + sub_len - 1);
                    self.cutoff_smoother.reset(v_last);
                    v0
                };
                let q_val = if res_const {
                    step_smoother_midpoint(&mut self.resonance_smoother, sub_len)
                } else {
                    let v0 = inputs.resonance.at(start);
                    let v_last = inputs.resonance.at(start + sub_len - 1);
                    self.resonance_smoother.reset(v_last);
                    v0
                };
                let (coeffs1, coeffs2) = SvfSectionCoeffs::calculate_pair(fc, q_val, sample_rate);
                for i in start..start + sub_len {
                    for ch in 0..channels {
                        let idx = i * channels + ch;
                        let mut s = coeffs1.process_low_pass(raw[idx], &mut self.state[ch * 2]);
                        if two_stage {
                            s = coeffs2.process_low_pass(s, &mut self.state[ch * 2 + 1]);
                        }
                        raw[idx] = s;
                    }
                }
                start += sub_len;
            }
            if !cutoff_const {
                self.cutoff = self.cutoff_smoother.current_value;
            }
            if !res_const {
                self.resonance = self.resonance_smoother.current_value;
            }
        }

        outputs.set_out(audio_in, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        GraphNode,
        graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext},
    };

    #[test]
    fn test_high_pass_attenuates_sub_and_passes_highs() {
        let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut hpf = HighPassNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 48000.0,
            channels: 2,
            ..ProcessContext::default()
        };

        // 50 Hz sine wave (should be heavily attenuated by 400 Hz 24 dB/oct HPF)
        let frames = 512;
        let mut low_buf = pool.get_audio_buffer(frames, 2);
        for i in 0..frames {
            let s = (i as f32 * core::f32::consts::TAU * 50.0 / 48000.0).sin();
            low_buf.as_raw_mut()[i * 2] = s;
            low_buf.as_raw_mut()[i * 2 + 1] = s;
        }
        let inputs = vec![
            DataValue::Audio(low_buf),
            DataValue::Control(400.0), // cutoff
            DataValue::Control(0.707), // resonance
            DataValue::Control(24.0),  // slope
            DataValue::Control(0.0),   // bypass
        ];
        let out = hpf.process_buffer(DataBatch::new(inputs), frames, &mut pool, &ctx);
        let out_audio = out.get(0).unwrap().as_audio().unwrap();
        let low_rms: f32 = (out_audio
            .as_raw()
            .iter()
            .skip(128)
            .map(|x| x * x)
            .sum::<f32>()
            / ((frames - 64) * 2) as f32)
            .sqrt();
        assert!(
            low_rms < 0.05,
            "50 Hz sine should be attenuated below -26 dB by 400 Hz 24dB/oct HPF, got RMS {low_rms}"
        );
    }

    #[test]
    fn test_high_pass_and_low_pass_snap_smoother_on_first_block() {
        let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut hpf = HighPassNode::default();
        let mut lpf = LowPassNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: 48000.0,
            channels: 1,
            ..ProcessContext::default()
        };

        let frames = 16;
        let in_hp = pool.get_audio_buffer(frames, 1);
        let in_lp = pool.get_audio_buffer(frames, 1);

        let hp_out = hpf.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_hp),
                DataValue::Control(1850.0),
                DataValue::Control(0.707),
                DataValue::Control(24.0),
                DataValue::Control(0.0),
            ]),
            frames,
            &mut pool,
            &ctx,
        );
        assert_eq!(hp_out.len(), 1);
        hp_out.return_to_pool(&mut pool);
        let lp_out = lpf.process_buffer(
            DataBatch::new(vec![
                DataValue::Audio(in_lp),
                DataValue::Control(8000.0),
                DataValue::Control(0.707),
                DataValue::Control(24.0),
                DataValue::Control(0.0),
            ]),
            frames,
            &mut pool,
            &ctx,
        );
        assert_eq!(lp_out.len(), 1);
        lp_out.return_to_pool(&mut pool);

        assert!(
            (hpf.cutoff_smoother.current_value - 1850.0).abs() < 1e-4,
            "HighPassNode must snap cutoff smoother to 1850 Hz on first block, got {}",
            hpf.cutoff_smoother.current_value
        );
        assert!(
            (lpf.cutoff_smoother.current_value - 8000.0).abs() < 1e-4,
            "LowPassNode must snap cutoff smoother to 8000 Hz on first block, got {}",
            lpf.cutoff_smoother.current_value
        );
    }

    #[test]
    fn test_high_pass_and_low_pass_set_parameter_settles_across_short_blocks() {
        const SR: f64 = 48_000.0;
        const SHORT_FRAMES: usize = 32;
        const SETTLE_BLOCKS: usize = 96;
        const INITIAL_HP_HZ: f32 = 520.0;
        const SNAPPED_HP_HZ: f32 = 20.0;
        const INITIAL_LP_HZ: f32 = 400.0;
        const SNAPPED_LP_HZ: f32 = 8_000.0;
        const SETTLE_TOLERANCE_HZ: f32 = 0.5;

        let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut hpf = HighPassNode::default();
        let mut lpf = LowPassNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            sample_rate: SR,
            channels: 2,
            ..ProcessContext::default()
        };

        hpf.set_parameter("cutoff", DataValue::Control(INITIAL_HP_HZ));
        lpf.set_parameter("cutoff", DataValue::Control(INITIAL_LP_HZ));
        let warm_hp = hpf.process_buffer(DataBatch::default(), SHORT_FRAMES, &mut pool, &ctx);
        let warm_lp = lpf.process_buffer(DataBatch::default(), SHORT_FRAMES, &mut pool, &ctx);
        pool.return_data_batch(warm_hp);
        pool.return_data_batch(warm_lp);

        hpf.set_parameter("cutoff", DataValue::Control(SNAPPED_HP_HZ));
        lpf.set_parameter("cutoff", DataValue::Control(SNAPPED_LP_HZ));
        for _ in 0..SETTLE_BLOCKS {
            let ob_hp = hpf.process_buffer(DataBatch::default(), SHORT_FRAMES, &mut pool, &ctx);
            let ob_lp = lpf.process_buffer(DataBatch::default(), SHORT_FRAMES, &mut pool, &ctx);
            pool.return_data_batch(ob_hp);
            pool.return_data_batch(ob_lp);
        }

        assert!(
            (hpf.cutoff_smoother.current_value - SNAPPED_HP_HZ).abs() < SETTLE_TOLERANCE_HZ,
            "HighPassNode froze at {} Hz instead of settling to {SNAPPED_HP_HZ} Hz",
            hpf.cutoff_smoother.current_value
        );
        assert!(
            (lpf.cutoff_smoother.current_value - SNAPPED_LP_HZ).abs() < SETTLE_TOLERANCE_HZ,
            "LowPassNode froze at {} Hz instead of settling to {SNAPPED_LP_HZ} Hz",
            lpf.cutoff_smoother.current_value
        );
    }
}
