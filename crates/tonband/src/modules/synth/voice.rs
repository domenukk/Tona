//! Polyphonic [`SynthVoice`] state, priority scoring, and [`Voice`] trait implementation.

use crate::{
    dsp::{
        EnvelopeState, LiteEnvelope, LiteNoise, LiteOscillator, LiteSvf,
        envelope_dahdsr::{DahdsrEnvelope, DahdsrStage},
        velocity_matrix::{EvaluatedVelocityMod, VelocityMatrix},
    },
    modules::voice_manager::Voice,
};

/// Initial phase offset (`0..1`) for oscillator 1.
pub const OSC1_INITIAL_PHASE: f32 = 0.0;
/// Default analog warmth / drift amount for oscillator 1.
pub const OSC1_DEFAULT_WARMTH: f32 = 0.10;
/// Initial phase offset (`0..1`) for oscillator 2.
pub const OSC2_INITIAL_PHASE: f32 = 0.193;
/// Default analog warmth / drift amount for oscillator 2.
pub const OSC2_DEFAULT_WARMTH: f32 = 0.14;
/// Initial phase offset (`0..1`) for oscillator 3.
pub const OSC3_INITIAL_PHASE: f32 = 0.671;
/// Default analog warmth / drift amount for oscillator 3.
pub const OSC3_DEFAULT_WARMTH: f32 = 0.18;
/// Initial phase offset (`0..1`) for the sub-oscillator.
pub const SUB_OSC_INITIAL_PHASE: f32 = 0.25;
/// Default analog warmth / drift amount for the sub-oscillator.
pub const SUB_OSC_DEFAULT_WARMTH: f32 = 0.08;

/// Voice steal priority score when the amplitude envelope is idle.
pub const PRIORITY_IDLE: f32 = 0.0;
/// Voice steal priority score when the amplitude envelope is in the release stage.
pub const PRIORITY_RELEASE: f32 = 10.0;
/// Voice steal priority score when the amplitude envelope is in the sustain stage.
pub const PRIORITY_SUSTAIN: f32 = 100.0;
/// Voice steal priority score when the amplitude envelope is in the decay stage.
pub const PRIORITY_DECAY: f32 = 200.0;
/// Voice steal priority score when the amplitude envelope is in the attack stage.
pub const PRIORITY_ATTACK: f32 = 1000.0;
/// Priority penalty subtracted from voices that are already fading out due to stealing.
pub const DYING_STEAL_PENALTY: f32 = 5000.0;

/// Envelope level threshold below which a voice is considered silent/idle.
pub const IDLE_LEVEL_EPSILON: f32 = 0.001;
/// Minimum normalized MIDI velocity when a positive note-on velocity is provided.
pub const MIN_NORM_VELOCITY: f32 = 0.01;
/// Full normalized MIDI velocity (`1.0`).
pub const DEFAULT_FULL_VELOCITY: f32 = 1.0;
/// One-pole low-pass filter coefficient at `48 kHz` used to smooth white noise in [`SynthVoice`].
pub const SYNTH_NOISE_LP_COEFF: f32 = 0.58;
/// Reference `-3 dB` cutoff frequency in Hz corresponding to [`SYNTH_NOISE_LP_COEFF`] (`0.58`) at `48 kHz`.
pub const SYNTH_NOISE_LP_CUTOFF_HZ: f32 = 7_088.615_7;

const MIN_NOISE_LP_COEFF: f32 = 0.001;
const MAX_NOISE_LP_COEFF: f32 = 1.0;
const NOISE_LP_NYQUIST_GUARD: f32 = 0.48;
const NOISE_LP_QUAD_SCALE: f32 = 2.0;
const INVALID_CACHE_BITS: u32 = u32::MAX;
const DEFAULT_MIDI_NOTE: u8 = 0;
const DEFAULT_MIDI_CHANNEL: u8 = 0;
const INITIAL_SCALAR_ZERO: f32 = 0.0;
const INITIAL_NOTE_AGE_SAMPLES: u32 = 0;
const DEBUG_STRUCT_NAME: &str = "SynthVoice";
const DEBUG_FIELD_NOTE: &str = "note";
const DEBUG_FIELD_ACTIVE: &str = "active";

/// Computes the sample-rate-invariant 1-pole noise low-pass coefficient from `1.0 / sample_rate`
/// by matching the exact discrete-time `-3 dB` magnitude corner `SYNTH_NOISE_LP_CUTOFF_HZ`.
#[inline]
#[must_use]
pub fn synth_noise_lp_coeff_from_inv_sr(inv_sr: f32) -> f32 {
    use crate::fast_math::ext::FastMathExt;
    if !(inv_sr > INITIAL_SCALAR_ZERO && inv_sr.is_finite()) {
        return SYNTH_NOISE_LP_COEFF;
    }
    let norm_fc = (SYNTH_NOISE_LP_CUTOFF_HZ * inv_sr).min(NOISE_LP_NYQUIST_GUARD);
    let c = MAX_NOISE_LP_COEFF - crate::fast_math::fast_cos_norm(norm_fc);
    let alpha = -c + (c * (c + NOISE_LP_QUAD_SCALE)).fast_sqrt();
    alpha.clamp(MIN_NOISE_LP_COEFF, MAX_NOISE_LP_COEFF)
}

/// A polyphonic synth voice using manual DSP for performance.
#[derive(Clone)]
pub struct SynthVoice {
    pub note: u8,
    pub active: bool,
    pub channel: u8,
    pub pressure: f32,
    pub timbre: f32,
    pub resonance: f32,
    pub osc1: LiteOscillator,
    pub osc2: LiteOscillator,
    pub osc3: LiteOscillator,
    pub sub_osc: LiteOscillator,
    pub noise: LiteNoise,
    /// One-pole low-pass filter state for warm analog noise coloring.
    pub noise_lp_state: f32,
    pub lfo: LiteOscillator,
    /// Dedicated per-voice vibrato phase (`0.0..1.0`) independent of `lfo`.
    pub vibrato_phase: f32,
    pub env: LiteEnvelope,
    /// Optional tension-shaped amplitude envelope used when explicit `*_curve` parameters are set.
    pub amp_curve_env: DahdsrEnvelope,
    pub use_amp_curve_env: bool,
    /// Independent per-voice filter DAHDSR envelope.
    pub filter_env: DahdsrEnvelope,
    /// Independent per-voice pitch ADSR envelope for percussive tom/pluck sweeps.
    pub pitch_env: LiteEnvelope,
    /// Evaluated per-note velocity modulation scalars.
    pub vel_mod: EvaluatedVelocityMod,
    /// Per-voice copy of node velocity matrix evaluated at note-on.
    pub velocity_matrix: VelocityMatrix,
    pub filter: LiteSvf,
    /// Second cascaded 2-pole SVF stage for warm 24 dB/oct (4-pole) analog low-pass roll-off.
    pub filter2: LiteSvf,
    /// Cached bit-pattern of last evaluated SVF cutoff frequency (`u32::MAX` when uninitialized).
    pub svf_cached_fc_bits: u32,
    /// Cached bit-pattern of last evaluated SVF raw resonance (`u32::MAX` when uninitialized).
    pub svf_cached_res_bits: u32,
    /// Cached bit-pattern of last evaluated `1.0 / sample_rate` (`u32::MAX` when uninitialized).
    pub svf_cached_inv_sr_bits: u32,
    /// Cached `(a1, a2, a3)` coefficients for `filter` (stage 1).
    pub svf_stage1_coeffs: (f32, f32, f32),
    /// Cached `(b1, b2, b3)` coefficients for `filter2` (stage 2 Butterworth cascade).
    pub svf_stage2_coeffs: (f32, f32, f32),
    /// Cached pre-warped SVF `g` (`tan(pi * fc / sr)`) for resonance-only updates.
    pub svf_cached_g: f32,
    /// Samples elapsed since note-on trigger (used for smooth delayed vibrato fade-in).
    pub note_age_samples: u32,
    pub pan: f32,
    /// Per-voice MPE pitch bend value (-1.0 to 1.0).
    pub pitch_bend: f32,
    /// Current slewed MIDI note for portamento glide.
    pub current_note: f32,
    /// Note velocity (0.0 to 1.0).
    pub velocity: f32,
    /// Whether the voice is dying (fading out due to stealing).
    pub dying: bool,
}

impl core::fmt::Debug for SynthVoice {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct(DEBUG_STRUCT_NAME)
            .field(DEBUG_FIELD_NOTE, &self.note)
            .field(DEBUG_FIELD_ACTIVE, &self.active)
            .finish_non_exhaustive()
    }
}

impl Default for SynthVoice {
    fn default() -> Self {
        let mut osc1 = LiteOscillator {
            phase: OSC1_INITIAL_PHASE,
            ..Default::default()
        };
        osc1.set_warmth(OSC1_DEFAULT_WARMTH);
        let mut osc2 = LiteOscillator {
            phase: OSC2_INITIAL_PHASE,
            ..Default::default()
        };
        osc2.set_warmth(OSC2_DEFAULT_WARMTH);
        let mut osc3 = LiteOscillator {
            phase: OSC3_INITIAL_PHASE,
            ..Default::default()
        };
        osc3.set_warmth(OSC3_DEFAULT_WARMTH);
        let mut sub_osc = LiteOscillator {
            phase: SUB_OSC_INITIAL_PHASE,
            ..Default::default()
        };
        sub_osc.set_warmth(SUB_OSC_DEFAULT_WARMTH);
        Self {
            note: DEFAULT_MIDI_NOTE,
            active: false,
            channel: DEFAULT_MIDI_CHANNEL,
            pressure: INITIAL_SCALAR_ZERO,
            timbre: INITIAL_SCALAR_ZERO,
            resonance: INITIAL_SCALAR_ZERO,
            osc1,
            osc2,
            osc3,
            sub_osc,
            noise: LiteNoise::default(),
            noise_lp_state: INITIAL_SCALAR_ZERO,
            lfo: LiteOscillator::default(),
            vibrato_phase: INITIAL_SCALAR_ZERO,
            env: LiteEnvelope::default(),
            amp_curve_env: DahdsrEnvelope::default(),
            use_amp_curve_env: false,
            filter_env: DahdsrEnvelope::default(),
            pitch_env: LiteEnvelope::default(),
            vel_mod: EvaluatedVelocityMod::default(),
            velocity_matrix: VelocityMatrix::default_synth(),
            filter: LiteSvf::default(),
            filter2: LiteSvf::default(),
            svf_cached_fc_bits: INVALID_CACHE_BITS,
            svf_cached_res_bits: INVALID_CACHE_BITS,
            svf_cached_inv_sr_bits: INVALID_CACHE_BITS,
            svf_stage1_coeffs: (
                INITIAL_SCALAR_ZERO,
                INITIAL_SCALAR_ZERO,
                INITIAL_SCALAR_ZERO,
            ),
            svf_stage2_coeffs: (
                INITIAL_SCALAR_ZERO,
                INITIAL_SCALAR_ZERO,
                INITIAL_SCALAR_ZERO,
            ),
            svf_cached_g: INITIAL_SCALAR_ZERO,
            note_age_samples: INITIAL_NOTE_AGE_SAMPLES,
            pan: INITIAL_SCALAR_ZERO,
            pitch_bend: INITIAL_SCALAR_ZERO,
            current_note: INITIAL_SCALAR_ZERO,
            velocity: DEFAULT_FULL_VELOCITY,
            dying: false,
        }
    }
}

impl SynthVoice {
    pub const fn trigger_release(&mut self) {
        self.env.release();
        self.amp_curve_env.release();
        self.filter_env.release();
        self.pitch_env.release();
    }

    pub fn trigger_release_fast(&mut self, sample_rate: f32) {
        self.dying = true;
        self.env.force_release_fast(sample_rate);
        self.amp_curve_env.force_release_fast(sample_rate);
        self.filter_env.force_release_fast(sample_rate);
        self.pitch_env.force_release_fast(sample_rate);
    }

    #[must_use]
    pub fn get_priority(&self) -> f32 {
        let state_score = match self.env.state {
            EnvelopeState::Idle => PRIORITY_IDLE,
            EnvelopeState::Release => PRIORITY_RELEASE,
            EnvelopeState::Sustain => PRIORITY_SUSTAIN,
            EnvelopeState::Decay => PRIORITY_DECAY,
            EnvelopeState::Attack => PRIORITY_ATTACK,
        };
        state_score + self.env.current_level
    }

    /// Sets analog drift / warmth on all oscillators in the voice.
    pub const fn set_warmth(&mut self, warmth: f32) {
        self.osc1.set_warmth(warmth);
        self.osc2.set_warmth(warmth);
        self.osc3.set_warmth(warmth);
        self.sub_osc.set_warmth(warmth);
    }

    /// Propagates the audio engine sample rate to all voice oscillators (`osc1..3`, `sub_osc`, `lfo`).
    #[inline]
    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        self.osc1.set_sample_rate(sample_rate);
        self.osc2.set_sample_rate(sample_rate);
        self.osc3.set_sample_rate(sample_rate);
        self.sub_osc.set_sample_rate(sample_rate);
        self.lfo.set_sample_rate(sample_rate);
    }
    /// Returns `true` when the active amplitude envelope (`amp_curve_env` when custom curves or
    /// AHDSR `hold` are enabled, otherwise `LiteEnvelope`) has reached `Idle`.
    #[inline]
    #[must_use]
    pub const fn is_amp_env_idle(&self) -> bool {
        if self.use_amp_curve_env {
            self.amp_curve_env.is_idle()
        } else {
            matches!(self.env.state, EnvelopeState::Idle)
        }
    }

    /// Immediately silences all envelopes and noise state for `GraphMessage::HardStop`.
    pub const fn hard_stop(&mut self) {
        self.active = false;
        self.dying = false;
        self.noise_lp_state = 0.0;
        self.env.state = EnvelopeState::Idle;
        self.env.current_level = 0.0;
        self.amp_curve_env.stage = DahdsrStage::Idle;
        self.amp_curve_env.current_level = 0.0;
        self.filter_env.stage = DahdsrStage::Idle;
        self.filter_env.current_level = 0.0;
        self.pitch_env.state = EnvelopeState::Idle;
        self.pitch_env.current_level = 0.0;
    }
}

impl Voice for SynthVoice {
    fn is_idle(&self) -> bool {
        let level = if self.use_amp_curve_env {
            self.amp_curve_env.current_level
        } else {
            self.env.current_level
        };
        (!self.active || self.is_amp_env_idle()) && level <= IDLE_LEVEL_EPSILON
    }

    fn steal_priority(&self) -> f32 {
        let mut priority = self.get_priority();
        if self.dying {
            // Dying voices are most stealable.
            priority -= DYING_STEAL_PENALTY;
        }
        priority
    }

    fn prepare_steal(&mut self, sample_rate: f32) {
        if self.active {
            self.trigger_release_fast(sample_rate);
        }
    }

    fn trigger_note(&mut self, note: u8, channel: u8, velocity: f32, sample_rate: f32) {
        self.set_sample_rate(sample_rate);
        let was_audible = self.active && self.env.current_level > IDLE_LEVEL_EPSILON;
        if self.current_note <= INITIAL_SCALAR_ZERO {
            self.current_note = f32::from(note);
        }
        self.note = note;
        self.channel = channel;
        self.active = true;
        self.dying = false;
        self.pitch_bend = INITIAL_SCALAR_ZERO;
        self.resonance = INITIAL_SCALAR_ZERO;
        self.note_age_samples = INITIAL_NOTE_AGE_SAMPLES;
        self.vibrato_phase = INITIAL_SCALAR_ZERO;
        let norm_vel = VelocityMatrix::normalize_midi_velocity(velocity);
        self.velocity = if velocity > INITIAL_SCALAR_ZERO {
            norm_vel.clamp(MIN_NORM_VELOCITY, DEFAULT_FULL_VELOCITY)
        } else {
            DEFAULT_FULL_VELOCITY
        };
        self.vel_mod = self.velocity_matrix.evaluate_midi_velocity(self.velocity);
        if was_audible {
            self.env.state = EnvelopeState::Attack;
            self.env.is_fade_out = false;
            self.amp_curve_env
                .retrigger_from_level(self.env.current_level);
            self.filter_env
                .retrigger_from_level(self.filter_env.current_level);
            self.pitch_env.state = EnvelopeState::Attack;
            self.pitch_env.is_fade_out = false;
        } else {
            self.filter.reset();
            self.filter2.reset();
            self.svf_cached_fc_bits = INVALID_CACHE_BITS;
            self.svf_cached_res_bits = INVALID_CACHE_BITS;
            self.noise_lp_state = INITIAL_SCALAR_ZERO;
            self.amp_curve_env.stage = DahdsrStage::Idle;
            self.amp_curve_env.current_level = INITIAL_SCALAR_ZERO;
            self.filter_env.stage = DahdsrStage::Idle;
            self.filter_env.current_level = INITIAL_SCALAR_ZERO;
            self.env.trigger();
            self.amp_curve_env.trigger();
            self.filter_env.trigger();
            self.pitch_env.trigger();
        }
    }

    fn trigger_note_legato(&mut self, note: u8, channel: u8, velocity: f32, sample_rate: f32) {
        self.set_sample_rate(sample_rate);
        if self.current_note <= INITIAL_SCALAR_ZERO {
            self.current_note = f32::from(self.note);
        }
        self.note = note;
        self.channel = channel;
        self.active = true;
        self.dying = false;
        let norm_vel = VelocityMatrix::normalize_midi_velocity(velocity);
        self.velocity = if velocity > INITIAL_SCALAR_ZERO {
            norm_vel.clamp(MIN_NORM_VELOCITY, DEFAULT_FULL_VELOCITY)
        } else {
            DEFAULT_FULL_VELOCITY
        };
        self.vel_mod = self.velocity_matrix.evaluate_midi_velocity(self.velocity);
        self.env.trigger_legato();
        self.amp_curve_env.trigger_legato();
        self.filter_env.trigger_legato();
        self.pitch_env.trigger_legato();
    }

    fn release_note(&mut self) {
        self.env.release();
        self.amp_curve_env.release();
        self.filter_env.release();
        self.pitch_env.release();
    }

    fn kill_sound(&mut self) {
        self.active = false;
        self.dying = false;
        self.env.state = EnvelopeState::Idle;
        self.env.current_level = INITIAL_SCALAR_ZERO;
        self.env.is_fade_out = false;
        self.amp_curve_env.stage = DahdsrStage::Idle;
        self.amp_curve_env.current_level = INITIAL_SCALAR_ZERO;
        self.filter_env.stage = DahdsrStage::Idle;
        self.filter_env.current_level = INITIAL_SCALAR_ZERO;
        self.pitch_env.state = EnvelopeState::Idle;
        self.pitch_env.current_level = INITIAL_SCALAR_ZERO;
        self.pitch_env.is_fade_out = false;
        self.filter.reset();
        self.filter2.reset();
        self.noise_lp_state = INITIAL_SCALAR_ZERO;
    }

    fn note(&self) -> u8 {
        self.note
    }

    fn channel(&self) -> u8 {
        self.channel
    }

    fn is_active(&self) -> bool {
        self.active
    }

    fn set_pressure(&mut self, pressure: f32) {
        self.pressure = pressure;
    }

    fn set_timbre(&mut self, timbre: f32) {
        self.timbre = timbre;
    }

    fn set_resonance(&mut self, resonance: f32) {
        self.resonance = resonance.clamp(INITIAL_SCALAR_ZERO, DEFAULT_FULL_VELOCITY);
    }

    fn set_pan(&mut self, pan: f32) {
        self.pan = pan;
    }

    fn set_pitch_bend(&mut self, value: f32) {
        self.pitch_bend = value;
    }
}
