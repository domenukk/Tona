use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;
use fast_rands::{Rand, StdRand};

use crate::{
    dsp::{LiteEnvelope, envelope::EnvelopeState},
    events::{MidiEvent, TimedMidiEvent},
    fast_math::ext::MissingFloatExt,
    graph::{AudioBufferPool, ProcessContext},
};

/// State for each channel's noise shaping filters.
#[derive(Debug, Clone, Default)]
struct ChannelNoiseState {
    /// Leaky integrator state for -6 dB/oct Brownian/Red noise.
    brown_state: f32,
    /// Paul Kellet 6-pole filter states for -3 dB/oct Pink noise.
    kellet_b: [f32; 6],
    /// Delayed white-noise zero term (`b6`) in Paul Kellet's -3 dB/oct pink filter.
    kellet_b6: f32,
    /// Last white noise sample for differentiator (+3 dB/oct Blue, +6 dB/oct Violet).
    last_white: f32,
    /// Band-passed vinyl dust crackle filter states (1.6-4.0 kHz).
    crackle_lp: f32,
    crackle_hp: f32,
    /// Short dust impulse envelope for vinyl crackle.
    crackle_env: f32,
    /// 33⅓ rpm (0.555 Hz) platter rumble phase in `[0, 1)`.
    platter_phase: f32,
}

/// An audio node that generates continuous spectral noise (Brownian -> Pink -> White -> Blue -> Violet -> Crackle).
///
/// **Note gate:** a free-running `Noise` (no note input, e.g. ambience or a modulation
/// source) is continuous. Once notes arrive it behaves like an instrument: each note opens an
/// attack/release gate scaled by velocity, so risers written as patterns stop with their notes.
///
/// **Note on click detection:** Noise inherently produces large sample-to-sample
/// deltas (>0.5), which are flagged by discontinuity detection. This is expected
/// behavior — not a smoothing deficiency.
#[audio_node]
#[node(name = "Noise", doc = "docs/modules/noise.md", source)]
#[inputs(
    color(
        Control,
        default = 0.5,
        min = 0.0,
        max = 2.0,
        doc = "Noise Color: 0.0=Brown/Red, 0.25=Pink, 0.5=White, 0.75=Blue, 1.0=Violet, 2.0=Crackle"
    ),
    midi(
        Midi,
        doc = "Note gate: notes open the noise with an attack/release envelope"
    )
)]
#[outputs(out(Audio, required, doc = "Audio Output"))]
pub struct NoiseNode {
    pub color: f32,
    /// Gate attack time in seconds (used once the node is note-gated).
    #[parameter(
        default = 0.005,
        min = 0.0005,
        max = 10.0,
        label = "Attack",
        unit = "s"
    )]
    pub attack: f32,
    /// Gate release time in seconds (used once the node is note-gated).
    #[parameter(default = 0.08, min = 0.001, max = 10.0, label = "Release", unit = "s")]
    pub release: f32,
    /// Stereo decorrelation width (`0.0` = correlated mono, `1.0` = fully decorrelated stereo).
    #[parameter(default = 1.0, min = 0.0, max = 1.0, label = "Width")]
    pub width: f32,
    /// Output amplitude gain (`0.0..=4.0`).
    #[parameter(default = 1.0, min = 0.0, max = 4.0, label = "Gain")]
    pub gain: f32,
    color_smoother: crate::dsp::ParameterSmoother,
    width_smoother: crate::dsp::ParameterSmoother,
    gain_smoother: crate::dsp::ParameterSmoother,
    smoothers_initialized: bool,
    rngs: Vec<StdRand>,
    states: Vec<ChannelNoiseState>,
    base_seed: u64,
    gate: NoteGate,
}

/// Standard MIDI Control Change 123: All Notes Off.
const MIDI_CC_ALL_NOTES_OFF: u8 = 123;

/// Note-driven amplitude gate. Inactive (pass-through) until the first note arrives.
#[derive(Debug, Clone)]
struct NoteGate {
    /// Set by the first note event; from then on the output follows `env`.
    note_driven: bool,
    env: LiteEnvelope,
    velocity: f32,
    held_notes: u32,
    pending: Vec<TimedMidiEvent>,
}

impl Default for NoteGate {
    fn default() -> Self {
        Self {
            note_driven: false,
            env: LiteEnvelope::default(),
            velocity: 1.0,
            held_notes: 0,
            pending: Vec::with_capacity(PENDING_EVENT_CAPACITY),
        }
    }
}

impl NoteGate {
    fn apply_event(&mut self, event: &MidiEvent) {
        match *event {
            MidiEvent::NoteOn { velocity, .. } if velocity > 0.0 => {
                self.note_driven = true;
                self.velocity = velocity.clamp(0.0, 1.0);
                self.held_notes = self.held_notes.saturating_add(1);
                self.env.retrigger();
            }
            MidiEvent::NoteOn { .. } | MidiEvent::NoteOff { .. } => {
                self.note_driven = true;
                self.held_notes = self.held_notes.saturating_sub(1);
                if self.held_notes == 0 {
                    self.env.release();
                }
            }
            MidiEvent::ControlChange {
                controller: MIDI_CC_ALL_NOTES_OFF,
                ..
            }
            | MidiEvent::Stop => {
                self.note_driven = true;
                self.hard_stop();
            }
            _ => {}
        }
    }

    /// Applies every pending event whose block offset is at or before `frame`.
    fn apply_due_events(&mut self, frame: usize, next_event: &mut usize) {
        while let Some(timed) = self.pending.get(*next_event) {
            if timed.timing as usize > frame {
                break;
            }
            let event = timed.event;
            self.apply_event(&event);
            *next_event += 1;
        }
    }

    const fn hard_stop(&mut self) {
        self.env.state = EnvelopeState::Idle;
        self.env.current_level = 0.0;
        self.held_notes = 0;
    }
}

/// Sustain level of the gate while a note is held.
const GATE_SUSTAIN_LEVEL: f32 = 1.0;
/// Decay time of the gate; irrelevant at full sustain but required by the envelope API.
const GATE_DECAY_S: f32 = 0.01;
/// Initial capacity of the pending note-event queue (avoids audio-thread allocation).
const PENDING_EVENT_CAPACITY: usize = 64;
/// Pre-allocated channel count for real-time zero-allocation processing.
const DEFAULT_PREALLOC_CHANNELS: usize = 8;
/// Default gate attack time in seconds.
const DEFAULT_ATTACK_S: f32 = 0.005;
/// Default gate release time in seconds.
const DEFAULT_RELEASE_S: f32 = 0.08;
/// Default color (white noise).
const DEFAULT_COLOR: f32 = 0.5;
/// Default stereo decorrelation width (`1.0` = fully decorrelated stereo).
const DEFAULT_STEREO_WIDTH: f32 = 1.0;
/// Default output gain.
const DEFAULT_GAIN: f32 = 1.0;
/// Parameter smoothing time constant in seconds (`8.0 ms`).
const NOISE_PARAM_SMOOTH_SECS: f32 = 0.008;
/// Default RNG seed.
const DEFAULT_NOISE_SEED: u64 = 0x5A17_9E37_79B9_7F4A;
/// Golden-ratio 64-bit increment for decorrelated per-channel seeds.
const SEED_CHANNEL_STRIDE: u64 = 0x9E37_79B9_7F4A_7C15;
/// Full-scale divisor mapping a `u32` random draw onto `[0, 1]`.
const U32_FULL_SCALE: f32 = 4_294_967_295.0;
/// Sample-rate-invariant corner frequency (Hz) for the Brownian (-6 dB/oct) leaky integrator.
const BROWN_CUTOFF_HZ: f32 = 56.0;
/// RMS-normalizing input scale for the Brownian leaky integrator.
const BROWN_INPUT_SCALE: f32 = 0.633_75;
/// Output gain trim for Brownian noise.
const BROWN_OUTPUT_GAIN: f32 = 1.8;
/// Paul Kellet 6-pole pink noise filter pole coefficients.
const KELLET_POLE: [f32; 6] = [0.99886, 0.99332, 0.96900, 0.86650, 0.55000, -0.7616];
/// Paul Kellet 6-pole pink noise filter input gains.
const KELLET_GAIN: [f32; 6] = [
    0.055_517_9,
    0.075_075_9,
    0.153_852,
    0.310_485_6,
    0.532_952_2,
    -0.016_898_0,
];
/// Direct white-noise feed-through weight in the Paul Kellet pink filter.
const KELLET_DIRECT_WHITE_GAIN: f32 = 0.536_2;
/// One-sample delayed white-noise weight (`b6`) in the Paul Kellet pink filter.
const KELLET_DELAYED_WHITE_GAIN: f32 = 0.115_926;
/// Output normalization factor for the Paul Kellet pink filter.
const KELLET_OUT_SCALE: f32 = 0.125;
/// Output normalization factor for +3 dB/oct Blue noise.
const BLUE_OUT_SCALE: f32 = 0.65;
/// Number of spectral interpolation segments across `[0.0, 1.0]`.
const COLOR_SEGMENTS: f32 = 4.0;

/// Computes sample-rate-invariant `(leak, input_gain)` coefficients for Brownian (-6 dB/oct) noise.
#[inline(always)]
#[must_use]
fn brown_filter_coeffs(sample_rate: f32) -> (f32, f32) {
    let sr = sample_rate.max(1.0);
    let leak = libm::expf(-core::f32::consts::TAU * BROWN_CUTOFF_HZ / sr);
    let in_gain = BROWN_INPUT_SCALE * libm::sqrtf((1.0 - leak * leak).max(0.0));
    (leak, in_gain)
}

/// Generates one sample of colored noise from a white draw, updating the shaping filters.
#[inline(always)]
fn shape_noise(
    state: &mut ChannelNoiseState,
    white: f32,
    color: f32,
    brown_coeffs: (f32, f32),
    sample_rate: f32,
) -> f32 {
    // 1. Brownian (Red) noise: sample-rate-invariant -6 dB/octave bilinear leaky integration
    let (brown_leak, brown_in_gain) = brown_coeffs;
    let prev_brown = state.brown_state;
    state.brown_state = state.brown_state * brown_leak + white * brown_in_gain;
    let brown = (f32::midpoint(state.brown_state, prev_brown) * BROWN_OUTPUT_GAIN).clamp(-1.0, 1.0);

    // 2. Pink noise: authentic Paul Kellet 6-pole + delayed-zero filter (-3.01 dB/octave)
    for ((b, &pole), &gain) in state
        .kellet_b
        .iter_mut()
        .zip(KELLET_POLE.iter())
        .zip(KELLET_GAIN.iter())
    {
        *b = pole * *b + white * gain;
    }
    let pink_sum =
        state.kellet_b.iter().sum::<f32>() + state.kellet_b6 + white * KELLET_DIRECT_WHITE_GAIN;
    state.kellet_b6 = white * KELLET_DELAYED_WHITE_GAIN;
    let pink = (pink_sum * KELLET_OUT_SCALE).clamp(-1.0, 1.0);

    // 3. Blue (+3 dB/oct) and Violet (+6 dB/oct)
    let diff = white - state.last_white;
    state.last_white = white;
    let violet = (diff * core::f32::consts::FRAC_1_SQRT_2).clamp(-1.0, 1.0);
    let blue = ((white + diff) * BLUE_OUT_SCALE).clamp(-1.0, 1.0);

    // 4. Continuous spectral interpolation (0.0..=1.0) or vinyl #crackle (1.0..=2.0)
    let val = if color <= 0.25 {
        let t = color * COLOR_SEGMENTS;
        brown * (1.0 - t) + pink * t
    } else if color <= 0.5 {
        let t = (color - 0.25) * COLOR_SEGMENTS;
        pink * (1.0 - t) + white * t
    } else if color <= 0.75 {
        let t = (color - 0.5) * COLOR_SEGMENTS;
        white * (1.0 - t) + blue * t
    } else if color <= 1.0 {
        let t = (color - 0.75) * COLOR_SEGMENTS;
        blue * (1.0 - t) + violet * t
    } else {
        let sr = sample_rate.max(1.0);
        state.platter_phase = MissingFloatExt::fract(state.platter_phase + 0.555 / sr);
        let platter_mod = 0.70 + 0.30 * crate::fast_math::fast_sin_norm(state.platter_phase);
        let surface_bed = (brown * 0.26 + pink * 0.14) * platter_mod;
        let u = f32::midpoint(white, 1.0);
        let trigger_prob = 12.0 / sr;
        if u < trigger_prob && state.crackle_env < 0.08 {
            state.crackle_env = 0.45 + 0.55 * (u / trigger_prob.max(1e-7));
        }
        state.crackle_env *= 0.965;
        state.crackle_lp += 0.22 * (white * state.crackle_env - state.crackle_lp);
        state.crackle_hp += 0.10 * (state.crackle_lp - state.crackle_hp);
        let dust = (state.crackle_lp - state.crackle_hp) * 0.88;
        let crackle = (surface_bed + dust).clamp(-0.85, 0.85);
        let t = (color - 1.0).clamp(0.0, 1.0);
        violet * (1.0 - t) + crackle * t
    };
    val.clamp(-1.0, 1.0)
}

impl Default for NoiseNode {
    fn default() -> Self {
        Self::with_seed(DEFAULT_NOISE_SEED)
    }
}

impl NoiseNode {
    /// Creates a new `NoiseNode` with a specific seed.
    #[must_use]
    pub fn with_seed(seed: u64) -> Self {
        let mut rngs = Vec::with_capacity(DEFAULT_PREALLOC_CHANNELS);
        for ch in 0..DEFAULT_PREALLOC_CHANNELS {
            let ch_seed = seed.wrapping_add((ch as u64).wrapping_mul(SEED_CHANNEL_STRIDE));
            rngs.push(StdRand::with_seed(ch_seed));
        }
        Self {
            color: DEFAULT_COLOR,
            attack: DEFAULT_ATTACK_S,
            release: DEFAULT_RELEASE_S,
            width: DEFAULT_STEREO_WIDTH,
            gain: DEFAULT_GAIN,
            color_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_COLOR,
                NOISE_PARAM_SMOOTH_SECS,
                48_000.0,
            ),
            width_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_STEREO_WIDTH,
                NOISE_PARAM_SMOOTH_SECS,
                48_000.0,
            ),
            gain_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_GAIN,
                NOISE_PARAM_SMOOTH_SECS,
                48_000.0,
            ),
            smoothers_initialized: false,
            rngs,
            states: vec![ChannelNoiseState::default(); DEFAULT_PREALLOC_CHANNELS],
            base_seed: seed,
            gate: NoteGate {
                pending: Vec::with_capacity(PENDING_EVENT_CAPACITY),
                ..NoteGate::default()
            },
        }
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    #[must_use]
    pub fn active_voices_impl(&self) -> u32 {
        u32::from(self.gate.note_driven && self.gate.env.state != EnvelopeState::Idle)
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub fn handle_midi_event_impl(&mut self, event: TimedMidiEvent) {
        self.gate.pending.push(event);
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::HardStop => self.gate.hard_stop(),
            crate::graph::GraphMessage::MidiEvent(events) => self.gate.pending.extend(events),
            _ => {
                crate::logging::debug!("[NoiseNode] Ignoring unhandled message: {message:?}");
            }
        }
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    pub fn reset_impl(&mut self) {
        for (ch, rng) in self.rngs.iter_mut().enumerate() {
            let ch_seed = self
                .base_seed
                .wrapping_add((ch as u64).wrapping_mul(SEED_CHANNEL_STRIDE));
            *rng = StdRand::with_seed(ch_seed);
        }
        for s in &mut self.states {
            *s = ChannelNoiseState::default();
        }
        self.gate.hard_stop();
        self.gate.note_driven = false;
        self.gate.velocity = 1.0;
        self.gate.pending.clear();
        self.smoothers_initialized = false;
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        if let Some(v) = value.as_control() {
            if !v.is_finite() {
                return;
            }
            match name {
                "color" | "colour" | "tone" | "type" => self.color = v.clamp(0.0, 2.0),
                "attack" | "att" => self.attack = v.clamp(0.0005, 10.0),
                "release" | "rel" => self.release = v.clamp(0.001, 10.0),
                "width" | "stereo_width" | "spread" | "decorrelation" => {
                    self.width = v.clamp(0.0, 1.0);
                }
                "gain" | "level" | "vol" | "volume" => self.gain = v.clamp(0.0, 4.0),
                _ => {}
            }
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        use crate::graph::DataValue;
        match name {
            "color" | "colour" | "tone" | "type" => Some(DataValue::Control(self.color)),
            "attack" | "att" => Some(DataValue::Control(self.attack)),
            "release" | "rel" => Some(DataValue::Control(self.release)),
            "width" | "stereo_width" | "spread" | "decorrelation" => {
                Some(DataValue::Control(self.width))
            }
            "gain" | "level" | "vol" | "volume" => Some(DataValue::Control(self.gain)),
            _ => None,
        }
    }

    fn sync_smoothers(&mut self, target_color: f32, sample_rate: f32) {
        let sr_f32 = sample_rate.max(1.0);
        if self.smoothers_initialized {
            self.color_smoother
                .set_alpha_from_time_constant_f32(NOISE_PARAM_SMOOTH_SECS, sr_f32);
            self.width_smoother
                .set_alpha_from_time_constant_f32(NOISE_PARAM_SMOOTH_SECS, sr_f32);
            self.gain_smoother
                .set_alpha_from_time_constant_f32(NOISE_PARAM_SMOOTH_SECS, sr_f32);
            self.color_smoother.set_target(target_color);
            self.width_smoother.set_target(self.width);
            self.gain_smoother.set_target(self.gain);
        } else {
            self.color_smoother = crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                target_color,
                NOISE_PARAM_SMOOTH_SECS,
                sr_f32,
            );
            self.width_smoother = crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                self.width,
                NOISE_PARAM_SMOOTH_SECS,
                sr_f32,
            );
            self.gain_smoother = crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                self.gain,
                NOISE_PARAM_SMOOTH_SECS,
                sr_f32,
            );
            self.smoothers_initialized = true;
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: NoiseNodeInputs,
        outputs: &mut NoiseNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        if self.rngs.len() < channels {
            let start = self.rngs.len();
            for ch in start..channels {
                let s = self
                    .base_seed
                    .wrapping_add((ch as u64).wrapping_mul(SEED_CHANNEL_STRIDE));
                self.rngs.push(StdRand::with_seed(s));
            }
            self.states.resize(channels, ChannelNoiseState::default());
        }

        let target_color = inputs.color.base().clamp(0.0, 2.0);
        if let Some(events) = inputs.midi {
            self.gate.note_driven = true;
            self.gate.pending.extend_from_slice(events.as_vec());
            pool.return_midi_buffer(events);
        }
        self.gate.pending.sort_unstable_by_key(|timed| timed.timing);
        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);
        self.sync_smoothers(target_color, sample_rate);
        let brown_coeffs = brown_filter_coeffs(sample_rate);
        self.gate.env.set_params(
            self.attack,
            GATE_DECAY_S,
            GATE_SUSTAIN_LEVEL,
            self.release,
            sample_rate,
        );

        let mut out_buf = pool.get_audio_buffer(frames, channels);
        let raw = out_buf.as_raw_mut();
        let mut next_event = 0;

        for i in 0..frames {
            self.gate.apply_due_events(i, &mut next_event);
            let color = self.color_smoother.process().clamp(0.0, 2.0);
            let width = self.width_smoother.process().clamp(0.0, 1.0);
            let base_gain = self.gain_smoother.process().clamp(0.0, 4.0);
            let gate_gain = if self.gate.note_driven {
                self.gate.env.process() * self.gate.velocity
            } else {
                1.0
            };
            let gain = base_gain * gate_gain;

            let mut ch0_sample = 0.0_f32;
            for ch in 0..channels {
                let r = (self.rngs[ch].next() as u32) as f32;
                let white = (r / U32_FULL_SCALE) * 2.0 - 1.0;
                let shaped = shape_noise(
                    &mut self.states[ch],
                    white,
                    color,
                    brown_coeffs,
                    sample_rate,
                );
                let out_s = if ch == 0 {
                    ch0_sample = shaped;
                    shaped
                } else if (width - 1.0).abs() <= 1e-5 {
                    shaped
                } else if width <= 1e-5 {
                    ch0_sample
                } else {
                    let angle = width * core::f32::consts::FRAC_PI_2;
                    let (sin_a, cos_a) = crate::fast_math::sincos_exact_f32(angle);
                    cos_a * ch0_sample + sin_a * shaped
                };
                raw[i * channels + ch] = out_s * gain;
            }
        }
        self.gate.apply_due_events(usize::MAX, &mut next_event);
        self.gate.pending.clear();
        outputs.set_out(out_buf, pool);
    }
}

impl core::fmt::Debug for NoiseNode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NoiseNode")
            .field("color", &self.color)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_noise_node_seeded_determinism() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node_a = NoiseNode::with_seed(42);
        let mut node_b = NoiseNode::with_seed(42);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 128;

        let inputs_a = DataBatch::default();
        let inputs_b = DataBatch::default();

        let out_a = node_a.process_buffer(inputs_a, frames, &mut pool, &context);
        let out_b = node_b.process_buffer(inputs_b, frames, &mut pool, &context);

        let buf_a = out_a[0].as_audio().expect("expected audio output");
        let buf_b = out_b[0].as_audio().expect("expected audio output");

        assert_eq!(
            buf_a.as_raw(),
            buf_b.as_raw(),
            "Same seed should produce identical noise"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_noise_node_output_clamped() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = NoiseNode::with_seed(12345);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 1024;

        let inputs = DataBatch::default();
        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let buf = outputs[0].as_audio().expect("expected audio output");

        for &sample in buf.as_raw() {
            assert!(
                (-1.0..=1.0).contains(&sample),
                "Noise sample {sample} out of [-1, 1]"
            );
        }

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_noise_node_nonzero_output() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = NoiseNode::with_seed(7);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 256;

        let inputs = DataBatch::default();
        let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
        let buf = outputs[0].as_audio().expect("expected audio output");

        let has_nonzero = buf.as_raw().iter().any(|&s| s.abs() > 1e-6);
        assert!(
            has_nonzero,
            "Noise generator should produce nonzero samples"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_noise_red_color_smoother_than_white() {
        // Red noise (color=0.0) should have smaller sample-to-sample deltas
        // than white noise (color=0.5) due to low-pass filtering.
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let frames = 1024;
        let context = ProcessContext::new(44100.0, 1, 0);

        // Generate red noise (color=0.0)
        let mut red_node = NoiseNode::with_seed(99);
        let mut pool = AudioBufferPool::new();
        let mut red_inputs = DataBatch::default();
        red_inputs.push(DataValue::Control(0.0)); // color = red
        let red_out = red_node.process_buffer(red_inputs, frames, &mut pool, &context);
        let red_buf = red_out[0].as_audio().expect("expected audio");
        let red_raw = red_buf.as_raw();

        let red_delta_sum: f32 = red_raw.windows(2).map(|w| (w[1] - w[0]).abs()).sum();

        // Generate white noise (color=0.5)
        let mut white_node = NoiseNode::with_seed(99);
        let mut white_inputs = DataBatch::default();
        white_inputs.push(DataValue::Control(0.5)); // color = white
        let white_out = white_node.process_buffer(white_inputs, frames, &mut pool, &context);
        let white_buf = white_out[0].as_audio().expect("expected audio");
        let white_raw = white_buf.as_raw();

        let white_delta_sum: f32 = white_raw.windows(2).map(|w| (w[1] - w[0]).abs()).sum();

        assert!(
            red_delta_sum < white_delta_sum,
            "Red noise delta sum ({red_delta_sum}) should be less than white ({white_delta_sum})"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_noise_different_seeds_produce_different_output() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node_a = NoiseNode::with_seed(1);
        let mut node_b = NoiseNode::with_seed(2);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);
        let frames = 128;

        let out_a = node_a.process_buffer(DataBatch::default(), frames, &mut pool, &context);
        let out_b = node_b.process_buffer(DataBatch::default(), frames, &mut pool, &context);

        let buf_a = out_a[0].as_audio().expect("expected audio");
        let buf_b = out_b[0].as_audio().expect("expected audio");

        assert_ne!(
            buf_a.as_raw(),
            buf_b.as_raw(),
            "Different seeds should produce different noise"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    const GATE_TEST_FRAMES: usize = 512;
    const GATE_NOTE_ON_FRAME: u32 = 128;
    const GATE_NOTE_OFF_FRAME: u32 = 192;
    const GATE_TEST_NOTE: u8 = 60;
    const SILENCE_THRESHOLD: f32 = 1e-6;

    fn note_event(timing: u32, on: bool) -> crate::events::TimedMidiEvent {
        let event = if on {
            crate::events::MidiEvent::NoteOn {
                channel: 0,
                note: GATE_TEST_NOTE,
                velocity: 1.0,
            }
        } else {
            crate::events::MidiEvent::NoteOff {
                channel: 0,
                note: GATE_TEST_NOTE,
                velocity: 0.0,
            }
        };
        crate::events::TimedMidiEvent { timing, event }
    }

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0_f32, |acc, s| acc.max(s.abs()))
    }

    #[test]
    fn test_noise_note_gate_silences_outside_notes() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = NoiseNode::with_seed(5);
        node.release = 0.001;
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);

        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Control(DEFAULT_COLOR));
        let mut midi = pool.get_midi_buffer();
        midi.as_vec_mut().push(note_event(GATE_NOTE_ON_FRAME, true));
        midi.as_vec_mut()
            .push(note_event(GATE_NOTE_OFF_FRAME, false));
        inputs.push(DataValue::Midi(midi));

        let out = node.process_buffer(inputs, GATE_TEST_FRAMES, &mut pool, &context);
        let raw = out[0].as_audio().expect("expected audio").as_raw();
        let on = GATE_NOTE_ON_FRAME as usize;
        let off = GATE_NOTE_OFF_FRAME as usize;

        assert!(
            peak(&raw[..on]) < SILENCE_THRESHOLD,
            "gated noise must be silent before the note"
        );
        assert!(
            peak(&raw[on..off]) > 0.05,
            "gated noise must sound while the note is held"
        );
        assert!(
            peak(&raw[GATE_TEST_FRAMES - 64..]) < SILENCE_THRESHOLD,
            "gated noise must be silent after the release"
        );
        assert_eq!(
            node.active_voices_impl(),
            0,
            "gate must be idle after release"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_noise_without_notes_stays_continuous() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut node = NoiseNode::with_seed(6);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);

        let out = node.process_buffer(DataBatch::default(), GATE_TEST_FRAMES, &mut pool, &context);
        let raw = out[0].as_audio().expect("expected audio").as_raw();
        assert!(
            peak(&raw[..GATE_NOTE_ON_FRAME as usize]) > 0.05,
            "un-gated noise must be continuous"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_noise_stereo_width_decorrelation_and_smooth_gain_step() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let frames = 4096;
        let context = ProcessContext::new(48_000.0, 2, 0);
        let mut pool = AudioBufferPool::new();

        // 1. width = 0.0 -> fully correlated mono across L and R
        let mut mono_node = NoiseNode::with_seed(101);
        mono_node.set_parameter("width", DataValue::Control(0.0));
        assert_eq!(
            mono_node.get_parameter("width"),
            Some(DataValue::Control(0.0))
        );
        let mono_out = mono_node.process_buffer(DataBatch::default(), frames, &mut pool, &context);
        let mono_raw = mono_out[0].as_audio().expect("expected audio").as_raw();
        let mut max_lr_diff = 0.0_f32;
        for pair in mono_raw.as_chunks::<2>().0 {
            max_lr_diff = max_lr_diff.max((pair[0] - pair[1]).abs());
        }
        assert!(
            max_lr_diff < 1e-6,
            "width=0.0 must produce identical L and R samples, got max diff {max_lr_diff}"
        );

        // 2. width = 1.0 -> decorrelated stereo with balanced L/R power
        let mut stereo_node = NoiseNode::with_seed(101);
        stereo_node.set_parameter("stereo_width", DataValue::Control(1.0));
        let stereo_out =
            stereo_node.process_buffer(DataBatch::default(), frames, &mut pool, &context);
        let stereo_raw = stereo_out[0].as_audio().expect("expected audio").as_raw();
        let mut dot = 0.0_f64;
        let mut pow_l = 0.0_f64;
        let mut pow_r = 0.0_f64;
        for pair in stereo_raw.as_chunks::<2>().0 {
            let l = f64::from(pair[0]);
            let r = f64::from(pair[1]);
            dot += l * r;
            pow_l += l * l;
            pow_r += r * r;
        }
        let corr = dot / (libm::sqrt(pow_l * pow_r) + 1e-12);
        assert!(
            corr.abs() < 0.08,
            "width=1.0 stereo noise should be decorrelated (|corr| < 0.08), got {corr}"
        );

        // 3. Smooth gain step from 0.0 to 1.0 without immediate full-scale jump
        let mut step_node = NoiseNode::with_seed(202);
        step_node.set_parameter("gain", DataValue::Control(0.0));
        let _warm = step_node.process_buffer(DataBatch::default(), 256, &mut pool, &context);
        step_node.set_parameter("gain", DataValue::Control(1.0));
        let step_out = step_node.process_buffer(DataBatch::default(), 256, &mut pool, &context);
        let step_raw = step_out[0].as_audio().expect("expected audio").as_raw();
        assert!(
            step_raw[0].abs() < 0.05 && step_raw[1].abs() < 0.05,
            "First sample after gain 0->1 step must be smoothed, got L={}, R={}",
            step_raw[0],
            step_raw[1]
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_noise_sample_rate_invariant_brownian_leak() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut pool = AudioBufferPool::new();
        let frames_44k = 8192;
        let frames_96k = 17832;

        let mut node_44k = NoiseNode::with_seed(777);
        let ctx_44k = ProcessContext::new(44_100.0, 1, 0);
        let mut in_44k = DataBatch::default();
        in_44k.push(DataValue::Control(0.0));
        let out_44k = node_44k.process_buffer(in_44k, frames_44k, &mut pool, &ctx_44k);
        let raw_44k = out_44k[0].as_audio().expect("audio 44k").as_raw();

        let mut node_96k = NoiseNode::with_seed(777);
        let ctx_96k = ProcessContext::new(96_000.0, 1, 0);
        let mut in_96k = DataBatch::default();
        in_96k.push(DataValue::Control(0.0));
        let out_96k = node_96k.process_buffer(in_96k, frames_96k, &mut pool, &ctx_96k);
        let raw_96k = out_96k[0].as_audio().expect("audio 96k").as_raw();

        // At 96 kHz (2.177x higher sample rate), adjacent samples are closer in time, so
        // the normalized step-to-RMS ratio must decrease as sample rate increases.
        let rms_44k = libm::sqrtf(raw_44k.iter().map(|s| s * s).sum::<f32>() / (frames_44k as f32));
        let rms_96k = libm::sqrtf(raw_96k.iter().map(|s| s * s).sum::<f32>() / (frames_96k as f32));
        let step_44k = raw_44k.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>()
            / (frames_44k as f32 * rms_44k);
        let step_96k = raw_96k.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>()
            / (frames_96k as f32 * rms_96k);

        assert!(
            step_96k < step_44k * 0.80,
            "Sample-rate-invariant Brownian noise must have smaller per-sample step at 96k ({step_96k:.4}) than 44.1k ({step_44k:.4})"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_noise_crackle_mode_produces_smooth_vinyl_surface_and_dust() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut pool = AudioBufferPool::new();
        let frames = 24_000;
        let mut node = NoiseNode::with_seed(404);
        node.set_parameter("color", DataValue::Control(2.0));
        assert_eq!(node.get_parameter("color"), Some(DataValue::Control(2.0)));
        let ctx = ProcessContext::new(48_000.0, 1, 0);
        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Control(2.0));
        let out = node.process_buffer(inputs, frames, &mut pool, &ctx);
        let raw = out[0].as_audio().expect("crackle audio").as_raw();
        let max_delta = raw
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max);
        let peak_val = peak(raw);
        assert!(peak_val > 0.05 && peak_val <= 1.0);
        assert!(
            max_delta < 0.45,
            "Crackle mode must stay below discontinuity threshold (got max_delta={max_delta})"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_sq_fx_pink_noise_true_3db_per_octave_slope_and_gain_param_metadata() {
        const SR_HZ: f32 = 48_000.0;
        const PINK_COLOR: f32 = 0.25;
        const WARMUP_FRAMES: usize = 4_096;
        const FFT_WIN: usize = 512;
        const WELCH_SEGMENTS: usize = 64;
        const TOTAL_FRAMES: usize = WARMUP_FRAMES + FFT_WIN * WELCH_SEGMENTS;
        // Exact 1-octave bin ranges for N=512 at 48 kHz (df = 93.75 Hz):
        // [10..20) = 937.5..1875 Hz (10 bins), [80..160) = 7500..15000 Hz (80 bins, 3 octaves up).
        const MID_BIN_START: usize = 10;
        const MID_BIN_END: usize = 20;
        const TOP_BIN_START: usize = 80;
        const TOP_BIN_END: usize = 160;
        const MAX_OCTAVE_BAND_TILT_DB: f64 = 1.0;

        let proto = NoiseNode::default();
        let param_names: Vec<alloc::string::String> =
            proto.parameters().into_iter().map(|p| p.name).collect();
        assert!(
            param_names.iter().any(|n| n == "gain") && param_names.iter().any(|n| n == "width"),
            "NoiseNode must register gain and width in parameters() metadata, got {param_names:?}"
        );

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();
        let mut node = NoiseNode::with_seed(2026);
        let ctx = ProcessContext::new(SR_HZ, 1, 0);
        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Control(PINK_COLOR));
        let out = node.process_buffer(inputs, TOTAL_FRAMES, &mut pool, &ctx);
        let raw = &out[0].as_audio().expect("pink audio").as_raw()[WARMUP_FRAMES..];

        let mut window = [0.0_f64; FFT_WIN];
        for (n, slot) in window.iter_mut().enumerate() {
            *slot = 0.5 * (1.0 - libm::cos(core::f64::consts::TAU * (n as f64) / (FFT_WIN as f64)));
        }
        let welch_octave_energy = |bin_lo: usize, bin_hi: usize| -> f64 {
            let mut total = 0.0_f64;
            for seg in 0..WELCH_SEGMENTS {
                let slice = &raw[seg * FFT_WIN..(seg + 1) * FFT_WIN];
                for k in bin_lo..bin_hi {
                    let omega = core::f64::consts::TAU * (k as f64) / (FFT_WIN as f64);
                    let (mut re, mut im) = (0.0_f64, 0.0_f64);
                    for (n, &s) in slice.iter().enumerate() {
                        let ws = f64::from(s) * window[n];
                        let ang = omega * (n as f64);
                        re += ws * libm::cos(ang);
                        im -= ws * libm::sin(ang);
                    }
                    total += re * re + im * im;
                }
            }
            total / (WELCH_SEGMENTS as f64)
        };
        let e_mid = welch_octave_energy(MID_BIN_START, MID_BIN_END);
        let e_top = welch_octave_energy(TOP_BIN_START, TOP_BIN_END);
        let diff_db = 10.0 * libm::log10(e_top / e_mid.max(1.0e-12));
        crate::buffer_pool::set_allow_pool_expansion(false);

        assert!(
            diff_db.abs() <= MAX_OCTAVE_BAND_TILT_DB,
            "True -3 dB/oct pink noise must have equal energy per octave (7.5-15kHz vs 0.94-1.88kHz within +/-{MAX_OCTAVE_BAND_TILT_DB} dB), got {diff_db:+.2} dB"
        );
    }
}
