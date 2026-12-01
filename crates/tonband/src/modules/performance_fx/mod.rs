use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    fast_math::FastMathExt,
    graph::{AudioBufferPool, ProcessContext},
};

mod buffers;
mod state;
mod wash;

pub use buffers::{EMBEDDED_STUTTER_FRAMES, EMBEDDED_TAPE_FRAMES};
use buffers::{
    INITIAL_STUTTER_FRAMES, INITIAL_TAPE_FRAMES, buffer_frames_for_sample_rate, raised_cosine_01,
    resize_exact_zeroed, step_svf, write_ring_contiguous, zero_ring_contiguous,
};
pub use state::PerformanceFxState;
use wash::{
    AVALANCHE_ENGAGE_THRESHOLD, ReverbWashTank, WashBlockParams, prepare_pooled_input,
    sanitize_clamped, sanitize_finite,
};

const BITCRUSH_STEPS: f32 = 16.0;
const BITCRUSH_MAX_SLEW: f32 = 3.0 / BITCRUSH_STEPS;
const STEREO_CHANNELS: usize = 2;
const STUTTER_CROSSFADE_LEN: usize = 128;
const STUTTER_ENGAGE_FADE_LEN: usize = 64;
const REVERSE_CROSSFADE_FRAMES: usize = 256;
const REVERSE_MIN_FRAMES: usize = 128;
const HALF_COSINE_SCALE: f32 = 0.5;
/// Symmetric 3-tap zero-phase magnetic tape playback gap weights (`0.16 + 0.68 + 0.16 == 1.0`).
const REVERSE_TAPE_GAP_SIDE: f32 = 0.16;
const REVERSE_TAPE_GAP_CENTER: f32 = 1.0 - 2.0 * REVERSE_TAPE_GAP_SIDE;
const GATE_FADE_LEN: usize = 64;
const FILTER_SWEEP_SPEED: f32 = 1.00012;
const FILTER_SWEEP_Q: f32 = 1.6;
const LPF_SWEEP_START_HZ: f32 = 18_000.0;
const LPF_SWEEP_MIN_HZ: f32 = 220.0;
const LPF_SWEEP_SPEED: f32 = 0.9989;
const LPF_SWEEP_Q: f32 = 0.85;
const FILTER_SWEEP_CLIP_CEILING: f32 = 0.96;
const PARAM_LPF_SWEEP: &str = "lpf_sweep";
const PARAM_GATE_DIV: &str = "gate_div";
/// Smooth vinyl-brake exponential time constant (`0.55 s` -> `~0.44` speed at `450 ms`, near-stop at `~1.6 s`).
const TAPE_STOP_TAU_SECS: f32 = 0.55;
const TAPE_STOP_REFERENCE_SR_HZ: f32 = 44_100.0;
const TAPE_STOP_RECOVERY_STEP: f32 = 0.0008;
const PITCH_RISE_GRAIN_FRAMES: f32 = 2048.0;
const PITCH_RISE_PHASE_INC: f32 = 1.0 / PITCH_RISE_GRAIN_FRAMES;
/// Initial backward grain offset (`3584.0` frames) safely behind `tape_write_ptr`.
pub const PITCH_RISE_INIT_OFFSET: f32 = PITCH_RISE_GRAIN_FRAMES * 1.75;
const MAX_PITCH_RISE_SPEED: f32 = 2.5;
const PITCH_RISE_ACCEL: f32 = 1.00004;
const PITCH_RISE_ENGAGE_SPAN: f32 = 0.016;
const SWEEP_COEFF_UPDATE_FRAMES: usize = 8;
const MIN_FILTER_SWEEP_HZ: f32 = 20.0;
const MAX_FILTER_SWEEP_HZ: f32 = 4_500.0;
const RESET_FILTER_SWEEP_HZ: f32 = 1_000.0;
const MIN_SAFE_SR_HZ: f32 = 8_000.0;
const MIN_SAFE_BPM: f32 = 20.0;
const DEFAULT_SAFE_BPM: f32 = 120.0;
const MAX_SAFE_BPM: f32 = 960.0;
const DEFAULT_STUTTER_DIV: f32 = 2.0;
const MAX_DIV_INDEX: f32 = 3.0;

const _: () = {
    assert!(EMBEDDED_STUTTER_FRAMES <= 22_050);
    assert!(EMBEDDED_STUTTER_FRAMES >= STUTTER_CROSSFADE_LEN * 2);
    assert!(EMBEDDED_TAPE_FRAMES <= 22_050);
    assert!(EMBEDDED_TAPE_FRAMES >= REVERSE_CROSSFADE_FRAMES * 4);
    assert!(EMBEDDED_TAPE_FRAMES as f32 >= PITCH_RISE_INIT_OFFSET * 2.0);
};

/// `PerformanceFxNode` struct.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "PerformanceFx",
    doc = "docs/modules/performance_fx.md",
    manual_state
)]
#[inputs(
    r#in(Audio, required, doc = "Audio Input"),
    stutter(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        integer,
        doc = "Stutter Toggle (0/1)"
    ),
    tape_stop(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        integer,
        doc = "Tape Stop Toggle (0/1)"
    ),
    bitcrush(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        integer,
        doc = "Bitcrush Toggle (0/1)"
    ),
    filter_sweep(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        integer,
        doc = "Sweep Toggle (0/1)"
    ),
    avalanche(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Avalanche Macro (0.0 - 1.0)"
    ),
    reverse(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        integer,
        doc = "Reverse Toggle (0/1)"
    ),
    stutter_div(
        Control,
        default = 2.0,
        min = 0.0,
        max = 3.0,
        integer,
        doc = "Stutter Division"
    ),
    gate(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        integer,
        doc = "Gate Chop Toggle (0/1)"
    ),
    pitch_rise(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        integer,
        doc = "Pitch Rise Toggle (0/1)"
    ),
    mix(
        Control,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "Wet/Dry Mix (0.0 - 1.0)"
    )
)]
#[outputs(out(Audio, required, doc = "FX Output"))]
pub struct PerformanceFxNode {
    pub stutter: f32,
    pub tape_stop: f32,
    pub bitcrush: f32,
    pub filter_sweep: f32,
    pub avalanche: f32,
    pub reverse: f32,
    pub stutter_div: f32,
    pub gate: f32,
    pub pitch_rise: f32,
    pub mix: f32,
    pub stutter_buffer: Vec<f32>,
    pub stutter_write_ptr: usize,
    pub stutter_read_ptr: f32,
    pub stutter_active: bool,
    pub stutter_length_samples: usize,
    pub stutter_anchor_samples: usize,
    pub last_stutter_div: f32,
    pub gate_div: f32,
    pub lpf_sweep: f32,
    pub lpf_cutoff: f32,
    pub lpf_ic1eq: [f32; 2],
    pub lpf_ic2eq: [f32; 2],
    pub lpf_engage_env: f32,
    pub tape_buffer: Vec<f32>,
    pub tape_write_ptr: usize,
    pub tape_read_ptr: f32,
    pub tape_speed: f32,
    pub tape_active: bool,
    pub bitcrush_held_sample: [f32; 2],
    pub bitcrush_out_sample: [f32; 2],
    pub bitcrush_counter: f32,
    pub filter_cutoff: f32,
    pub filter_sweep_disengage_env: f32,
    pub ic1eq: [f32; 2],
    pub ic2eq: [f32; 2],
    pub sample_rate: f32,
    pub gate_counter: usize,
    pub pitch_rise_speed: f32,
    pub pitch_rise_offset_a: f32,
    pub pitch_rise_offset_b: f32,
    pub pitch_rise_phase: f32,
    pub pitch_rise_disengage_env: f32,
    pub pitch_rise_active: bool,
    pub reverse_read_ptr: f32,
    pub reverse_next_ptr: f32,
    pub reverse_length_samples: usize,
    pub reverse_walked_frames: usize,
    pub reverse_disengage_env: f32,
    pub reverse_active: bool,
    pub gate_envelope: f32,
    pub gate_was_open: bool,
    pub stutter_engage_env: f32,
    pub pitch_rise_lp_state: [f32; 2],
    pub idle_silent_samples: usize,
    wash_tank: ReverbWashTank,
}

impl Default for PerformanceFxNode {
    fn default() -> Self {
        let stutter_cap = INITIAL_STUTTER_FRAMES * STEREO_CHANNELS;
        let tape_cap = INITIAL_TAPE_FRAMES * STEREO_CHANNELS;
        Self {
            stutter: 0.0,
            tape_stop: 0.0,
            bitcrush: 0.0,
            filter_sweep: 0.0,
            avalanche: 0.0,
            reverse: 0.0,
            stutter_div: 2.0,
            stutter_buffer: vec![0.0; stutter_cap],
            stutter_write_ptr: 0,
            stutter_read_ptr: 0.0,
            stutter_active: false,
            stutter_length_samples: 0,
            stutter_anchor_samples: 0,
            last_stutter_div: 2.0,
            gate_div: 2.0,
            lpf_sweep: 0.0,
            lpf_cutoff: LPF_SWEEP_START_HZ,
            lpf_ic1eq: [0.0; 2],
            lpf_ic2eq: [0.0; 2],
            lpf_engage_env: 0.0,
            tape_buffer: vec![0.0; tape_cap],
            tape_write_ptr: 0,
            tape_read_ptr: 0.0,
            tape_speed: 1.0,
            tape_active: false,
            bitcrush_held_sample: [0.0; 2],
            bitcrush_out_sample: [0.0; 2],
            bitcrush_counter: 0.0,
            filter_cutoff: MIN_FILTER_SWEEP_HZ,
            filter_sweep_disengage_env: 0.0,
            ic1eq: [0.0; 2],
            ic2eq: [0.0; 2],
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            gate: 0.0,
            pitch_rise: 0.0,
            mix: 1.0,
            gate_counter: 0,
            pitch_rise_speed: 1.0,
            pitch_rise_offset_a: PITCH_RISE_INIT_OFFSET,
            pitch_rise_offset_b: PITCH_RISE_INIT_OFFSET,
            pitch_rise_phase: 0.0,
            pitch_rise_disengage_env: 0.0,
            pitch_rise_active: false,
            reverse_read_ptr: 0.0,
            reverse_next_ptr: 0.0,
            reverse_length_samples: 0,
            reverse_walked_frames: 0,
            reverse_disengage_env: 0.0,
            reverse_active: false,
            gate_envelope: 1.0,
            gate_was_open: true,
            stutter_engage_env: 0.0,
            pitch_rise_lp_state: [0.0; 2],
            idle_silent_samples: tape_cap.max(stutter_cap),
            wash_tank: ReverbWashTank::new(),
        }
    }
}

impl PerformanceFxNode {
    #[inline]
    fn read_reverse_tap(
        tape_buffer: &[f32],
        ptr: f32,
        has_both_neighbors: bool,
        channels: usize,
        ch: usize,
        tape_len: usize,
    ) -> f32 {
        let i0 = ptr.fast_floor() as usize;
        let base_frame = (i0 / channels) * channels;
        let center = tape_buffer[(base_frame + ch) % tape_len];
        if !has_both_neighbors || tape_len < channels * 3 {
            return center;
        }
        let prev = tape_buffer[(base_frame + tape_len - channels + ch) % tape_len];
        let next = tape_buffer[(base_frame + channels + ch) % tape_len];
        REVERSE_TAPE_GAP_SIDE * (prev + next) + REVERSE_TAPE_GAP_CENTER * center
    }

    #[inline]
    #[must_use]
    fn division_period_secs(beat_period: f32, div_index: f32) -> f32 {
        if div_index > 2.5 {
            beat_period / 8.0
        } else if div_index > 1.5 {
            beat_period / 4.0
        } else if div_index > 0.5 {
            beat_period / 2.0
        } else {
            beat_period
        }
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        let Some(v) = value.as_control().filter(|x| x.is_finite()) else {
            return;
        };
        match name {
            PARAM_LPF_SWEEP => self.lpf_sweep = v.clamp(0.0, 1.0),
            PARAM_GATE_DIV => self.gate_div = v.clamp(0.0, 3.0),
            _ => {}
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        match name {
            PARAM_LPF_SWEEP => Some(crate::graph::DataValue::Control(self.lpf_sweep)),
            PARAM_GATE_DIV => Some(crate::graph::DataValue::Control(self.gate_div)),
            _ => None,
        }
    }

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
    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        let factor = 1; // Simplified
        8 * (factor - 1)
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::Custom(_custom) => {
                // handle custom messages
            }
            _ => {
                crate::logging::debug!(
                    "[PerformanceFxNode] Ignoring unhandled message: {message:?}"
                );
            }
        }
    }

    fn reset_ring_playheads(&mut self) {
        self.stutter_write_ptr = 0;
        self.stutter_read_ptr = 0.0;
        self.stutter_active = false;
        self.stutter_length_samples = 0;
        self.stutter_anchor_samples = 0;
        self.last_stutter_div = 2.0;
        self.gate_div = 2.0;
        self.lpf_sweep = 0.0;
        self.lpf_cutoff = LPF_SWEEP_START_HZ;
        self.lpf_ic1eq = [0.0; 2];
        self.lpf_ic2eq = [0.0; 2];
        self.lpf_engage_env = 0.0;
        self.stutter_engage_env = 0.0;
        self.tape_write_ptr = 0;
        self.tape_read_ptr = 0.0;
        self.tape_speed = 1.0;
        self.tape_active = false;
        self.reverse_active = false;
        self.reverse_read_ptr = 0.0;
        self.reverse_next_ptr = 0.0;
        self.reverse_length_samples = 0;
        self.reverse_walked_frames = 0;
        self.reverse_disengage_env = 0.0;
        self.filter_sweep_disengage_env = 0.0;
        self.pitch_rise_active = false;
        self.pitch_rise_disengage_env = 0.0;
        self.pitch_rise_speed = 1.0;
        self.pitch_rise_offset_a = PITCH_RISE_INIT_OFFSET;
        self.pitch_rise_offset_b = PITCH_RISE_INIT_OFFSET;
        self.pitch_rise_phase = 0.0;
        self.pitch_rise_lp_state = [0.0; 2];
        self.idle_silent_samples = self.tape_buffer.len().max(self.stutter_buffer.len());
    }

    fn record_idle_silence(&mut self, total_samples: usize) {
        let tape_len = self.tape_buffer.len();
        let stutter_len = self.stutter_buffer.len();
        let max_ring = tape_len.max(stutter_len);
        if self.idle_silent_samples < max_ring {
            zero_ring_contiguous(
                &mut self.tape_buffer,
                &mut self.tape_write_ptr,
                total_samples,
            );
            zero_ring_contiguous(
                &mut self.stutter_buffer,
                &mut self.stutter_write_ptr,
                total_samples,
            );
            self.idle_silent_samples = self.idle_silent_samples.saturating_add(total_samples);
        } else if tape_len > 0 && stutter_len > 0 {
            self.tape_write_ptr = (self.tape_write_ptr + total_samples) % tape_len;
            self.stutter_write_ptr = (self.stutter_write_ptr + total_samples) % stutter_len;
        }
        self.bitcrush_held_sample = [0.0; 2];
        self.bitcrush_out_sample = [0.0; 2];
    }

    pub fn reset_impl(&mut self) {
        self.stutter_buffer.fill(0.0);
        self.tape_buffer.fill(0.0);
        self.reset_ring_playheads();
        self.bitcrush_held_sample = [0.0; 2];
        self.bitcrush_out_sample = [0.0; 2];
        self.bitcrush_counter = 0.0;
        self.filter_cutoff = RESET_FILTER_SWEEP_HZ;
        self.filter_sweep_disengage_env = 0.0;
        self.ic1eq = [0.0; 2];
        self.ic2eq = [0.0; 2];
        self.gate_counter = 0;
        self.wash_tank.reset();
        self.gate_envelope = 1.0;
        self.gate_was_open = true;
    }

    fn resize_stereo_buffers(&mut self, stutter_frames: usize, tape_frames: usize) {
        resize_exact_zeroed(
            &mut self.stutter_buffer,
            stutter_frames.max(1) * STEREO_CHANNELS,
        );
        resize_exact_zeroed(&mut self.tape_buffer, tape_frames.max(1) * STEREO_CHANNELS);
        self.reset_ring_playheads();
    }

    /// Pre-allocates or caps the stereo stutter and tape buffers for `sample_rate` without
    /// transient double-allocation on embedded PSRAM targets.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::f64_to_f32_soft_free(sample_rate);
        if sr.is_finite() && sr >= 1.0 {
            self.sample_rate = sr;
        }
        let (stutter_frames, tape_frames) = buffer_frames_for_sample_rate(self.sample_rate);
        self.resize_stereo_buffers(stutter_frames, tape_frames);
    }

    /// Caps `stutter_buffer` and `tape_buffer` to `EMBEDDED_STUTTER_FRAMES` and
    /// `EMBEDDED_TAPE_FRAMES` so host tests can exercise exact `target_os = "none"` sizing.
    pub fn apply_embedded_buffer_caps(&mut self) {
        self.resize_stereo_buffers(EMBEDDED_STUTTER_FRAMES, EMBEDDED_TAPE_FRAMES);
    }

    #[inline]
    fn is_all_fx_idle(&self) -> bool {
        !self.stutter_active
            && self.stutter_engage_env <= 0.0
            && !self.tape_active
            && self.tape_speed >= 1.0
            && self.bitcrush <= 0.5
            && self.filter_sweep <= 0.5
            && self.filter_sweep_disengage_env <= 0.0
            && self.avalanche <= AVALANCHE_ENGAGE_THRESHOLD
            && !self.wash_tank.is_active()
            && self.lpf_sweep <= 0.5
            && self.lpf_engage_env <= 0.0
            && !self.reverse_active
            && self.reverse_disengage_env <= 0.0
            && self.gate <= 0.5
            && self.gate_envelope >= 1.0
            && !self.pitch_rise_active
            && self.pitch_rise_disengage_env <= 0.0
    }

    pub(crate) fn process(
        &mut self,
        inputs: PerformanceFxNodeInputs,
        outputs: &mut PerformanceFxNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let raw_sr = crate::fast_math::sample_rate_f32(context.sample_rate);
        let new_sr = if raw_sr.is_finite() && raw_sr >= MIN_SAFE_SR_HZ {
            raw_sr
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        #[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
        if (new_sr - self.sample_rate).abs() > 0.5
            && self.stutter_buffer.len() != EMBEDDED_STUTTER_FRAMES * STEREO_CHANNELS
        {
            #[cfg(feature = "std")]
            let in_rt = crate::safety::is_in_real_time_context();
            #[cfg(not(feature = "std"))]
            let in_rt = false;
            let (want_stutter, want_tape) = buffer_frames_for_sample_rate(new_sr);
            if !in_rt
                && (self.stutter_buffer.len() < want_stutter * STEREO_CHANNELS
                    || self.tape_buffer.len() < want_tape * STEREO_CHANNELS)
            {
                self.resize_stereo_buffers(want_stutter, want_tape);
            }
        }
        self.sample_rate = new_sr;
        let channels = context.channels.min(STEREO_CHANNELS);
        let safe_bpm = sanitize_clamped(
            context.transport.bpm,
            DEFAULT_SAFE_BPM,
            MIN_SAFE_BPM,
            MAX_SAFE_BPM,
        );

        self.stutter = sanitize_clamped(inputs.stutter.base(), 0.0, 0.0, 1.0);
        self.tape_stop = sanitize_clamped(inputs.tape_stop.base(), 0.0, 0.0, 1.0);
        self.bitcrush = sanitize_clamped(inputs.bitcrush.base(), 0.0, 0.0, 1.0);
        self.filter_sweep = sanitize_clamped(inputs.filter_sweep.base(), 0.0, 0.0, 1.0);
        self.reverse = sanitize_clamped(inputs.reverse.base(), 0.0, 0.0, 1.0);
        self.gate = sanitize_clamped(inputs.gate.base(), 0.0, 0.0, 1.0);
        self.pitch_rise = sanitize_clamped(inputs.pitch_rise.base(), 0.0, 0.0, 1.0);
        self.avalanche = sanitize_clamped(inputs.avalanche.base(), 0.0, 0.0, 1.0);
        self.stutter_div = sanitize_clamped(
            inputs.stutter_div.base(),
            DEFAULT_STUTTER_DIV,
            0.0,
            MAX_DIV_INDEX,
        );
        self.mix = sanitize_clamped(inputs.mix.base(), 1.0, 0.0, 1.0);

        if self.pitch_rise > 0.5 && !self.pitch_rise_active {
            self.pitch_rise_active = true;
            if self.pitch_rise_disengage_env <= 0.0 {
                self.pitch_rise_speed = 1.0;
                self.pitch_rise_phase = 0.0;
                self.pitch_rise_offset_a = PITCH_RISE_INIT_OFFSET;
                self.pitch_rise_offset_b = PITCH_RISE_INIT_OFFSET;
                self.pitch_rise_lp_state = [0.0; 2];
            }
            self.pitch_rise_disengage_env = 1.0;
        } else if self.pitch_rise <= 0.5 {
            self.pitch_rise_active = false;
        }

        if self.reverse > 0.5 && !self.reverse_active {
            self.reverse_active = true;
            let beat_period = 60.0 / safe_bpm;
            let max_rev_frames = (self.tape_buffer.len() / channels.max(1) / 4).max(1);
            let min_rev_frames = REVERSE_MIN_FRAMES.min(max_rev_frames);
            let rev_frames = ((self.sample_rate * beat_period * 0.5) as usize)
                .clamp(min_rev_frames, max_rev_frames);
            self.reverse_length_samples = rev_frames * channels;
            let tape_len = self.tape_buffer.len().max(channels.max(1));
            let phase_frames =
                if context.transport.playing && context.transport.position_samples > 0 {
                    (context.transport.position_samples as u64 % rev_frames as u64) as usize
                } else {
                    0
                };
            self.reverse_read_ptr = ((self.tape_write_ptr + tape_len - channels) % tape_len) as f32;
            self.reverse_next_ptr = self.reverse_read_ptr;
            self.reverse_walked_frames = phase_frames.min(rev_frames.saturating_sub(1));
            self.reverse_disengage_env = 1.0;
        } else if self.reverse <= 0.5 {
            self.reverse_active = false;
        }

        if self.gate <= 0.5 {
            self.gate_counter = 0;
        }

        let stutter_requested = self.stutter > 0.5 || self.avalanche > 0.9;
        let div_changed =
            self.stutter_active && (self.stutter_div - self.last_stutter_div).abs() > 0.25;
        if (stutter_requested && !self.stutter_active) || div_changed {
            let was_active = self.stutter_active;
            self.stutter_active = true;
            self.last_stutter_div = self.stutter_div;
            let beat_period = 60.0 / safe_bpm;
            let div_beats = Self::division_period_secs(beat_period, self.stutter_div);
            let max_stutter = (self.stutter_buffer.len() / 2).max(channels.max(1));
            let min_stutter = (channels * 64).min(max_stutter);
            self.stutter_length_samples = ((self.sample_rate * div_beats) as usize * channels)
                .clamp(min_stutter, max_stutter);
            let div_frames = (self.stutter_length_samples / channels.max(1)).max(1);
            let phase_frames =
                if context.transport.playing && context.transport.position_samples > 0 {
                    (context.transport.position_samples as u64 % div_frames as u64) as usize
                } else {
                    0
                };
            let phase_samples = phase_frames * channels;
            if was_active {
                self.stutter_anchor_samples = self.stutter_anchor_samples.min(
                    self.stutter_buffer
                        .len()
                        .saturating_sub(self.stutter_length_samples),
                );
            } else {
                self.stutter_anchor_samples = phase_samples;
            }
            self.stutter_read_ptr = phase_samples as f32;
        } else if !stutter_requested {
            self.stutter_active = false;
        }

        if self.tape_stop > 0.5 && !self.tape_active {
            self.tape_active = true;
            self.tape_speed = 1.0;
            self.tape_read_ptr = self.tape_write_ptr as f32;
        } else if self.tape_stop <= 0.5 && self.tape_active {
            self.tape_active = false;
        }

        let tape_len = self.tape_buffer.len();
        let stutter_len = self.stutter_buffer.len();
        let total_samples = frames * channels;

        if self.is_all_fx_idle() {
            self.filter_cutoff = MIN_FILTER_SWEEP_HZ;
            self.lpf_cutoff = LPF_SWEEP_START_HZ;
            self.bitcrush_counter = 0.0;
            let out_buf = prepare_pooled_input(inputs.r#in, frames, channels, pool);
            if out_buf.is_silent() {
                self.record_idle_silence(total_samples);
            } else {
                let src = &out_buf.as_raw()[..total_samples.min(out_buf.as_raw().len())];
                write_ring_contiguous(&mut self.tape_buffer, &mut self.tape_write_ptr, src);
                write_ring_contiguous(&mut self.stutter_buffer, &mut self.stutter_write_ptr, src);
                self.idle_silent_samples = 0;
                let ready_frames = out_buf.frames();
                if ready_frames > 0 && channels > 0 {
                    let last_base = (ready_frames - 1) * channels;
                    for ch in 0..channels {
                        let s = src.get(last_base + ch).map_or(0.0, |&v| v);
                        self.bitcrush_held_sample[ch] = s;
                        self.bitcrush_out_sample[ch] = s;
                    }
                }
            }
            outputs.set_out(out_buf, pool);
            return;
        }

        self.idle_silent_samples = 0;
        let mut audio_buf = prepare_pooled_input(inputs.r#in, frames, channels, pool);
        let proc_frames = frames.min(audio_buf.frames());

        let raw_out = audio_buf.as_raw_mut();
        let mut hp_coeffs = (1.0 / FILTER_SWEEP_Q, 0.0_f32, 0.0_f32, 0.0_f32);
        let mut lp_coeffs = (0.0_f32, 0.0_f32, 0.0_f32);
        let sr_safe = self.sample_rate.max(MIN_SAFE_SR_HZ);
        let tape_decel = libm::expf(-1.0 / (sr_safe * TAPE_STOP_TAU_SECS));
        let tape_recovery_step = TAPE_STOP_RECOVERY_STEP * (TAPE_STOP_REFERENCE_SR_HZ / sr_safe);
        let wash_params = WashBlockParams::compute(self.avalanche, sr_safe);

        for i in 0..proc_frames {
            let crush_factor = self.update_envelopes();
            let hp_active = self.filter_sweep > 0.5 || self.filter_sweep_disengage_env > 0.0;
            let lp_active = self.lpf_sweep > 0.5 || self.lpf_engage_env > 0.0;
            if hp_active && (i & (SWEEP_COEFF_UPDATE_FRAMES - 1)) == 0 {
                hp_coeffs = Self::svf_coefficients(self.filter_cutoff, sr_safe);
            }
            if lp_active && (i & (SWEEP_COEFF_UPDATE_FRAMES - 1)) == 0 {
                lp_coeffs = Self::svf_coefficients_with_q(self.lpf_cutoff, sr_safe, LPF_SWEEP_Q);
            }
            let (k, a1, a2, a3) = hp_coeffs;
            let (a1_lp, a2_lp, a3_lp) = lp_coeffs;
            let hp_w = if hp_active {
                raised_cosine_01(self.filter_sweep_disengage_env)
            } else {
                0.0
            };
            let lpf_w = if lp_active {
                raised_cosine_01(self.lpf_engage_env)
            } else {
                0.0
            };

            let gate_open = if self.gate > 0.5 {
                let beat_period = 60.0 / safe_bpm;
                let div_beats = Self::division_period_secs(beat_period, self.gate_div);
                let gate_period_frames = ((sr_safe * div_beats) as usize).max(1);
                let frame_idx = if context.transport.playing {
                    context.transport.position_samples.max(0) as usize + i
                } else {
                    self.gate_counter / channels.max(1)
                };
                (frame_idx % gate_period_frames) < gate_period_frames / 2
            } else {
                true
            };
            let gate_target = if gate_open { 1.0_f32 } else { 0.0_f32 };
            let ramp_step = 1.0 / GATE_FADE_LEN as f32;
            if self.gate_envelope < gate_target {
                self.gate_envelope = (self.gate_envelope + ramp_step).min(1.0);
            } else if self.gate_envelope > gate_target {
                self.gate_envelope = (self.gate_envelope - ramp_step).max(0.0);
            }
            let gate_gain = raised_cosine_01(self.gate_envelope);

            let mut dry_frame = [0.0_f32; STEREO_CHANNELS];
            let mut wet_frame = [0.0_f32; STEREO_CHANNELS];
            for ch in 0..channels {
                let idx = i * channels + ch;
                let dry_sample = sanitize_finite(raw_out[idx], 0.0);
                dry_frame[ch] = dry_sample;
                let mut sample = dry_sample;

                self.tape_buffer[(self.tape_write_ptr + ch) % tape_len] = sample;
                if self.tape_active || self.tape_speed < 0.9999 {
                    let tape_frames = (tape_len / channels).max(1);
                    let frame_pos = self.tape_read_ptr / channels as f32;
                    let f0 = frame_pos.fast_floor() as usize;
                    let frac = frame_pos - frame_pos.fast_floor();
                    let i0_ch = (f0 % tape_frames) * channels + ch;
                    let i1_ch = ((f0 + 1) % tape_frames) * channels + ch;
                    let s0 = self.tape_buffer[i0_ch];
                    let s1 = self.tape_buffer[i1_ch];
                    let w = self.tape_speed.clamp(0.0, 1.0);
                    let tape_sample = (s0 + frac * (s1 - s0)) * w;
                    sample = if self.tape_active {
                        tape_sample
                    } else {
                        tape_sample * (1.0 - w) + dry_sample * w
                    };
                }

                if !self.stutter_active && self.stutter_engage_env <= 0.0 {
                    self.stutter_buffer[(self.stutter_write_ptr + ch) % stutter_len] = sample;
                }
                if (self.stutter_active || self.stutter_engage_env > 0.0)
                    && self.stutter_length_samples > 0
                {
                    let anchor_back = (self.stutter_anchor_samples + self.stutter_length_samples)
                        .min(stutter_len);
                    let loop_start =
                        (self.stutter_write_ptr + stutter_len - anchor_back) % stutter_len;
                    let pos = self.stutter_read_ptr.fast_floor() as usize;
                    let main_idx = (loop_start + (pos / channels) * channels + ch) % stutter_len;
                    let main_sample = self.stutter_buffer[main_idx];

                    // Pre-roll raised-cosine crossfade at loop boundary so wrap to pos=0 is
                    // C1-continuous, plus a 64-frame raised-cosine engage/disengage crossfade.
                    let max_loop_xfade = (self.stutter_length_samples / channels.max(1) / 2).max(1);
                    let xfade_len = STUTTER_CROSSFADE_LEN.min(max_loop_xfade) as f32;
                    let remaining_samples = self.stutter_length_samples.saturating_sub(pos);
                    let dist_to_wrap = (remaining_samples / channels) as f32;
                    let loop_sample = if dist_to_wrap < xfade_len {
                        let xfade_alpha = raised_cosine_01(dist_to_wrap / xfade_len);
                        let pre_idx =
                            (loop_start + stutter_len - remaining_samples + ch) % stutter_len;
                        let pre_sample = self.stutter_buffer[pre_idx];
                        main_sample * xfade_alpha + pre_sample * (1.0 - xfade_alpha)
                    } else {
                        main_sample
                    };
                    let w = raised_cosine_01(self.stutter_engage_env);
                    sample = dry_sample * (1.0 - w) + loop_sample * w;
                }

                if (self.reverse_active || self.reverse_disengage_env > 0.0)
                    && self.reverse_length_samples > 0
                    && channels > 0
                {
                    let rev_frames = (self.reverse_length_samples / channels).max(1);
                    let xfade_frames = REVERSE_CROSSFADE_FRAMES.min(rev_frames / 2).max(1);
                    let xfade_start_frame = rev_frames.saturating_sub(xfade_frames);
                    if self.reverse_walked_frames == xfade_start_frame && ch == 0 {
                        self.reverse_next_ptr =
                            ((self.tape_write_ptr + tape_len - channels) % tape_len) as f32;
                    }
                    let rev_sample = Self::read_reverse_tap(
                        &self.tape_buffer,
                        self.reverse_read_ptr,
                        self.reverse_walked_frames > 0,
                        channels,
                        ch,
                        tape_len,
                    );
                    let wet_rev = if self.reverse_walked_frames >= xfade_start_frame {
                        let k = self.reverse_walked_frames - xfade_start_frame;
                        let progress = ((k + 1) as f32 / (xfade_frames + 1) as f32).clamp(0.0, 1.0);
                        let w_new = HALF_COSINE_SCALE
                            * (1.0 - crate::fast_math::fast_cos(core::f32::consts::PI * progress));
                        let next_rev_sample = Self::read_reverse_tap(
                            &self.tape_buffer,
                            self.reverse_next_ptr,
                            k > 0,
                            channels,
                            ch,
                            tape_len,
                        );
                        rev_sample * (1.0 - w_new) + next_rev_sample * w_new
                    } else {
                        rev_sample
                    };
                    let w_eng = raised_cosine_01(self.reverse_disengage_env);
                    sample = sample * (1.0 - w_eng) + wet_rev * w_eng;
                }

                if self.bitcrush > 0.5 {
                    if (i % crush_factor as usize) == 0 {
                        let q = (sample * BITCRUSH_STEPS).fast_round() / BITCRUSH_STEPS;
                        self.bitcrush_held_sample[ch] = if sample.abs() > 0.001 && q == 0.0 {
                            (1.0 / BITCRUSH_STEPS) * sample.signum()
                        } else {
                            q
                        };
                    }
                    let target = self.bitcrush_held_sample[ch];
                    let diff = target - self.bitcrush_out_sample[ch];
                    self.bitcrush_out_sample[ch] = if diff.abs() <= BITCRUSH_MAX_SLEW {
                        target
                    } else {
                        self.bitcrush_out_sample[ch] + BITCRUSH_MAX_SLEW * diff.signum()
                    };
                    sample = self.bitcrush_out_sample[ch];
                } else {
                    self.bitcrush_held_sample[ch] = sample;
                    self.bitcrush_out_sample[ch] = sample;
                }

                if lp_active {
                    if !self.lpf_ic1eq[ch].is_finite() || !self.lpf_ic2eq[ch].is_finite() {
                        self.lpf_ic1eq[ch] = 0.0;
                        self.lpf_ic2eq[ch] = 0.0;
                    }
                    let (_, v2) = step_svf(
                        sample,
                        (a1_lp, a2_lp, a3_lp),
                        &mut self.lpf_ic1eq[ch],
                        &mut self.lpf_ic2eq[ch],
                    );
                    self.lpf_ic1eq[ch] = sanitize_finite(self.lpf_ic1eq[ch], 0.0);
                    self.lpf_ic2eq[ch] = sanitize_finite(self.lpf_ic2eq[ch], 0.0);
                    let lp_wet = FILTER_SWEEP_CLIP_CEILING
                        * crate::fast_math::fast_tanh(
                            sanitize_finite(v2, 0.0) / FILTER_SWEEP_CLIP_CEILING,
                        );
                    sample = sample * (1.0 - lpf_w) + lp_wet * lpf_w;
                }

                if hp_active {
                    if !self.ic1eq[ch].is_finite() || !self.ic2eq[ch].is_finite() {
                        self.ic1eq[ch] = 0.0;
                        self.ic2eq[ch] = 0.0;
                    }
                    let (v1, v2) = step_svf(
                        sample,
                        (a1, a2, a3),
                        &mut self.ic1eq[ch],
                        &mut self.ic2eq[ch],
                    );
                    self.ic1eq[ch] = sanitize_finite(self.ic1eq[ch], 0.0);
                    self.ic2eq[ch] = sanitize_finite(self.ic2eq[ch], 0.0);
                    let hp_raw = sanitize_finite(sample - k * v1 - v2, 0.0);
                    let hp_wet = FILTER_SWEEP_CLIP_CEILING
                        * crate::fast_math::fast_tanh(hp_raw / FILTER_SWEEP_CLIP_CEILING);
                    sample = sample * (1.0 - hp_w) + hp_wet * hp_w;
                }
                wet_frame[ch] = sanitize_finite(sample, 0.0);
            }

            if self.avalanche > AVALANCHE_ENGAGE_THRESHOLD || self.wash_tank.is_active() {
                if channels == 1 {
                    let [washed_l, _] = self.wash_tank.process_stereo_frame(
                        wet_frame[0],
                        wet_frame[0],
                        self.avalanche,
                        &wash_params,
                    );
                    wet_frame[0] = washed_l;
                } else if channels >= STEREO_CHANNELS {
                    wet_frame = self.wash_tank.process_stereo_frame(
                        wet_frame[0],
                        wet_frame[1],
                        self.avalanche,
                        &wash_params,
                    );
                }
            }

            for ch in 0..channels {
                let idx = i * channels + ch;
                let dry_sample = dry_frame[ch];
                let mut sample = wet_frame[ch];

                if self.pitch_rise_active || self.pitch_rise_disengage_env > 0.0 {
                    // Dual half-overlapping Hann-windowed pitch-shifting grains with explicit
                    // per-grain backward offsets (`pitch_rise_offset_a`, `pitch_rise_offset_b`)
                    // advancing by `1.0 - pitch_rise_speed` and resetting only at Hann zeros.
                    let tape_frames = (tape_len / channels).max(1);
                    let write_frame = (self.tape_write_ptr / channels) as f32;
                    let w0 = HALF_COSINE_SCALE
                        * (1.0 - crate::fast_math::fast_cos_norm(self.pitch_rise_phase));
                    let w1 = 1.0 - w0;

                    let read_grain_at_offset = |offset_frames: f32| -> f32 {
                        let frame_pos = crate::dsp::rem_euclid_f32(
                            write_frame - offset_frames,
                            tape_frames as f32,
                        );
                        let f0 = frame_pos.fast_floor() as usize;
                        let gf = frame_pos - frame_pos.fast_floor();
                        let g0_ch = (f0 % tape_frames) * channels + ch;
                        let g1_ch = ((f0 + 1) % tape_frames) * channels + ch;
                        let a = self.tape_buffer[g0_ch];
                        let b = self.tape_buffer[g1_ch];
                        a + gf * (b - a)
                    };

                    let wet_grain = sanitize_finite(
                        read_grain_at_offset(self.pitch_rise_offset_a) * w0
                            + read_grain_at_offset(self.pitch_rise_offset_b) * w1,
                        0.0,
                    );
                    // Dynamic anti-aliasing low-pass filter scaling as 1 / pitch_rise_speed
                    // so upward varispeed resampling never aliases or magnifies step slopes.
                    let aa_alpha = (0.36 / self.pitch_rise_speed.max(1.0)).clamp(0.12, 0.36);
                    let prev_lp = sanitize_finite(self.pitch_rise_lp_state[ch], 0.0);
                    self.pitch_rise_lp_state[ch] =
                        sanitize_finite(prev_lp + aa_alpha * (wet_grain - prev_lp), 0.0);
                    let filtered_grain = self.pitch_rise_lp_state[ch];
                    let engage_alpha =
                        ((self.pitch_rise_speed - 1.0) / PITCH_RISE_ENGAGE_SPAN).clamp(0.0, 1.0);
                    let eff_alpha = engage_alpha * raised_cosine_01(self.pitch_rise_disengage_env);
                    sample = sample * (1.0 - eff_alpha) + filtered_grain * eff_alpha;
                }

                if self.gate > 0.5 || self.gate_envelope < 1.0 {
                    sample *= gate_gain;
                }
                let mix = sanitize_clamped(self.mix, 1.0, 0.0, 1.0);
                raw_out[idx] = sanitize_finite(dry_sample * (1.0 - mix) + sample * mix, 0.0);
            }

            self.tape_write_ptr = (self.tape_write_ptr + channels) % tape_len;
            if !self.stutter_active && self.stutter_engage_env <= 0.0 {
                self.stutter_write_ptr = (self.stutter_write_ptr + channels) % stutter_len;
            }

            if self.avalanche > 0.9 && !self.stutter_active {
                self.stutter_active = true;
                if self.stutter_engage_env <= 0.0 {
                    // FX Phase-Lock: derive from transport BPM (1/16 note)
                    let beat_period = 60.0 / safe_bpm;
                    let max_stutter = (stutter_len / 2).max(channels.max(1));
                    let min_stutter = (channels * 64).min(max_stutter);
                    self.stutter_length_samples = ((sr_safe * beat_period / 4.0) as usize
                        * channels)
                        .clamp(min_stutter, max_stutter);
                    self.stutter_read_ptr = 0.0;
                }
            }

            if self.tape_active || self.tape_speed < 1.0 {
                if self.tape_active {
                    self.tape_speed *= tape_decel;
                    if self.tape_speed < 0.001 {
                        self.tape_speed = 0.0;
                    }
                } else {
                    self.tape_speed = (self.tape_speed + tape_recovery_step).min(1.0);
                }
                self.tape_read_ptr += self.tape_speed * channels as f32;
                if self.tape_read_ptr >= tape_len as f32 {
                    self.tape_read_ptr -= tape_len as f32;
                }
            }

            if (self.stutter_active || self.stutter_engage_env > 0.0)
                && self.stutter_length_samples > 0
            {
                let step = 1.0 / STUTTER_ENGAGE_FADE_LEN as f32;
                if self.stutter_active {
                    self.stutter_engage_env = (self.stutter_engage_env + step).min(1.0);
                } else {
                    self.stutter_engage_env = (self.stutter_engage_env - step).max(0.0);
                }
                self.stutter_read_ptr += channels as f32;
                if self.stutter_read_ptr >= self.stutter_length_samples as f32 {
                    self.stutter_read_ptr -= self.stutter_length_samples as f32;
                }
            }

            if (self.reverse_active || self.reverse_disengage_env > 0.0)
                && self.reverse_length_samples > 0
                && channels > 0
            {
                if !self.reverse_active {
                    let step = 1.0 / STUTTER_ENGAGE_FADE_LEN as f32;
                    self.reverse_disengage_env = (self.reverse_disengage_env - step).max(0.0);
                }
                let rev_frames = (self.reverse_length_samples / channels).max(1);
                let xfade_frames = REVERSE_CROSSFADE_FRAMES.min(rev_frames / 2).max(1);
                let xfade_start_frame = rev_frames.saturating_sub(xfade_frames);
                self.reverse_read_ptr -= channels as f32;
                if self.reverse_read_ptr < 0.0 {
                    self.reverse_read_ptr += tape_len as f32;
                }
                if self.reverse_walked_frames >= xfade_start_frame {
                    self.reverse_next_ptr -= channels as f32;
                    if self.reverse_next_ptr < 0.0 {
                        self.reverse_next_ptr += tape_len as f32;
                    }
                }
                self.reverse_walked_frames += 1;
                if self.reverse_walked_frames >= rev_frames {
                    self.reverse_read_ptr = self.reverse_next_ptr;
                    self.reverse_walked_frames = xfade_frames;
                }
            }
            if self.gate > 0.5 {
                self.gate_counter = self.gate_counter.wrapping_add(channels);
            }
            if self.pitch_rise_active || self.pitch_rise_disengage_env > 0.0 {
                if self.pitch_rise_active {
                    self.pitch_rise_speed =
                        (self.pitch_rise_speed * PITCH_RISE_ACCEL).min(MAX_PITCH_RISE_SPEED);
                } else {
                    let step = 1.0 / STUTTER_ENGAGE_FADE_LEN as f32;
                    self.pitch_rise_disengage_env = (self.pitch_rise_disengage_env - step).max(0.0);
                }
                let delta_offset = 1.0 - self.pitch_rise_speed;
                self.pitch_rise_offset_a += delta_offset;
                self.pitch_rise_offset_b += delta_offset;
                let prev_phase = self.pitch_rise_phase;
                let next_phase = prev_phase + PITCH_RISE_PHASE_INC;
                if next_phase >= 1.0 {
                    self.pitch_rise_phase = next_phase - 1.0;
                    self.pitch_rise_offset_a = PITCH_RISE_INIT_OFFSET;
                } else {
                    if prev_phase < 0.5 && next_phase >= 0.5 {
                        self.pitch_rise_offset_b = PITCH_RISE_INIT_OFFSET;
                    }
                    self.pitch_rise_phase = next_phase;
                }
                if !self.pitch_rise_active && self.pitch_rise_disengage_env <= 0.0 {
                    self.pitch_rise_speed = 1.0;
                    self.pitch_rise_lp_state = [0.0; 2];
                }
            }
        }
        outputs.set_out(audio_buf, pool);
    }

    fn update_envelopes(&mut self) -> f32 {
        let fade_step = 1.0 / STUTTER_ENGAGE_FADE_LEN as f32;
        if self.lpf_sweep > 0.5 {
            self.lpf_engage_env = (self.lpf_engage_env + fade_step).min(1.0);
            self.lpf_cutoff = (self.lpf_cutoff * LPF_SWEEP_SPEED).max(LPF_SWEEP_MIN_HZ);
        } else if self.lpf_engage_env > 0.0 {
            self.lpf_engage_env = (self.lpf_engage_env - fade_step).max(0.0);
            if self.lpf_engage_env <= 0.0 {
                self.lpf_cutoff = LPF_SWEEP_START_HZ;
                self.lpf_ic1eq = [0.0; 2];
                self.lpf_ic2eq = [0.0; 2];
            }
        } else {
            self.lpf_cutoff = LPF_SWEEP_START_HZ;
        }
        if self.filter_sweep > 0.5 {
            self.filter_sweep_disengage_env = 1.0;
            self.filter_cutoff = (self.filter_cutoff * FILTER_SWEEP_SPEED).min(MAX_FILTER_SWEEP_HZ);
        } else if self.filter_sweep_disengage_env > 0.0 {
            self.filter_sweep_disengage_env =
                (self.filter_sweep_disengage_env - fade_step).max(0.0);
            if self.filter_sweep_disengage_env <= 0.0 {
                self.filter_cutoff = MIN_FILTER_SWEEP_HZ;
                self.ic1eq = [0.0; 2];
                self.ic2eq = [0.0; 2];
            }
        } else {
            self.filter_cutoff = MIN_FILTER_SWEEP_HZ;
        }
        if self.bitcrush > 0.5 {
            let target = 20.0;
            let current = 2.0 + (self.bitcrush_counter * 0.0001).clamp(0.0, target);
            self.bitcrush_counter += 1.0;
            current
        } else {
            self.bitcrush_counter = 0.0;
            1.0
        }
    }

    #[inline]
    #[must_use]
    fn svf_coefficients(cutoff_hz: f32, sample_rate: f32) -> (f32, f32, f32, f32) {
        let k = 1.0 / FILTER_SWEEP_Q;
        let (a1, a2, a3) = Self::svf_coefficients_with_q(cutoff_hz, sample_rate, FILTER_SWEEP_Q);
        (k, a1, a2, a3)
    }

    #[inline]
    #[must_use]
    fn svf_coefficients_with_q(cutoff_hz: f32, sample_rate: f32, q: f32) -> (f32, f32, f32) {
        let g = crate::fast_math::fast_tan_for_filter(cutoff_hz, 1.0 / sample_rate);
        let k = 1.0 / q;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        (a1, a2, a3)
    }
}

#[cfg(test)]
mod tests;
