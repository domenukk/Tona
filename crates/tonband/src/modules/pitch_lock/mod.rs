use alloc::{vec, vec::Vec};
use core::num::NonZeroUsize;

use audio_engine_macros::audio_node;
use grain_psola::{finite_or, varispeed_nominal_delay};

#[cfg(test)]
use crate::events::{MidiEvent, TimedMidiEvent};
use crate::{
    dsp::ParameterSmoother,
    fast_math::FastMathExt,
    graph::{AudioBufferPool, DataValue, ProcessContext},
};

mod state_and_scales;
pub use state_and_scales::{
    MAX_PITCH_LOCK_SCALE_INDEX, PITCH_LOCK_MODE_CHORD, PITCH_LOCK_MODE_MELODY,
    PITCH_LOCK_MODE_SCALE, PitchLockState, SCALE_INTERVALS,
};

/// Base analysis window size at the reference sample rate (`44,100 Hz`; `~34.8 ms` covering ~2 periods at `55 Hz`).
const BASE_ANALYSIS_WINDOW_SIZE: usize = 1536;
const MAX_WINDOW_MS: f32 = 100.0;
/// How often pitch detection runs (in samples). 512 samples ≈ 11.6ms at 44.1kHz.
const BASE_ANALYSIS_HOP_SIZE: usize = 512;
/// Nominal pitch-analysis lookahead / hop buffer length reported for PDC (`512` samples).
pub const PITCH_BUFFER_LEN: usize = BASE_ANALYSIS_HOP_SIZE;
/// Reference sample rate for scaling analysis parameters.
const REFERENCE_SAMPLE_RATE: f32 = 44100.0;
/// RMS threshold below which pitch detection is skipped (silence gate).
const SILENCE_RMS_THRESHOLD: f32 = 0.001;
/// Maximum number of pitch candidates tracked during YIN detection.
const MAX_PITCH_CANDIDATES: usize = 16;
/// How much to widen the tau search range around the previous pitch (±20%).
const TAU_SEARCH_MARGIN: f32 = 0.2;
/// Maximum simultaneous harmony voices in `Chord` (`#chord`) mode.
pub const MAX_HARMONY_VOICES: usize = 4;
/// Maximum simultaneous MIDI notes tracked on the real-time thread without heap allocation.
const MAX_ACTIVE_MIDI_NOTES: usize = 8;

/// Vocal pitch correction, MIDI melody lock, and polyphonic chord harmonizer (`PitchLock`).
#[audio_node]
#[node(name = "PitchLock", doc = "docs/modules/pitch_lock.md", manual_state)]
#[inputs(
    r#in(Audio, required, doc = "Audio In"),
    midi(Midi, doc = "MIDI notes for Melody/Chord mode")
)]
#[outputs(out(Audio, required, doc = "Audio Out"))]
pub struct PitchLockNode {
    #[parameter(
        min = 0.0,
        max = 1.0,
        default = 0.5,
        label = "Speed",
        doc = "Correction speed (0.0 = slow, 1.0 = instant)"
    )]
    pub speed: f32,
    #[parameter(
        min = 0.0,
        max = 1.0,
        default = 1.0,
        label = "Amount",
        doc = "Correction amount (0.0 = none, 1.0 = full)"
    )]
    pub amount: f32,
    #[parameter(
        min = 0.0,
        max = 1.0,
        default = 1.0,
        label = "Mix",
        doc = "Dry/wet mix (0.0 = dry, 1.0 = wet)"
    )]
    pub mix: f32,
    #[parameter(
        min = 0.0,
        max = 11.0,
        default = 0.0,
        integer,
        label = "Root",
        doc = "Scale root pitch class (0 = C, 1 = C#, ..., 11 = B)"
    )]
    pub root: f32,
    #[parameter(
        min = 0.0,
        max = 20.0,
        default = 0.0,
        integer,
        label = "Scale",
        doc = "Scale preset (0 = Chromatic, 1 = Major, 2 = Minor, 3 = Dorian, 4 = Phrygian, 5 = Lydian, 6 = Mixolydian, 7 = Locrian, 8 = HarmonicMinor, 9 = MelodicMinor, 10 = PentMajor, 11 = PentMinor, 12 = Blues, 13 = PhrygianDominant, 14 = HungarianMinor, 15 = WholeTone, 16 = Arabic, 17 = JapaneseInzen, 18 = Hirajoshi, 19 = Slendro, 20 = Pelog)"
    )]
    pub scale: f32,
    #[parameter(
        min = 0.0,
        max = 2.0,
        default = 0.0,
        integer,
        label = "Mode",
        doc = "Pitch target mode (0 = Scale, 1 = Melody, 2 = Chord)"
    )]
    pub mode: f32,
    #[parameter(
        min = 0.0,
        max = 1.0,
        default = 1.0,
        boolean,
        label = "Formant Preserve",
        doc = "Whether to preserve vocal formants during pitch shifts"
    )]
    pub formant_preserve: f32,
    #[parameter(
        min = -12.0,
        max = 12.0,
        default = 0.0,
        label = "Formant Shift",
        unit = "st",
        doc = "Additional formant spectral tilt shift in semitones"
    )]
    pub formant_shift: f32,
    #[parameter(
        min = -24.0,
        max = 24.0,
        default = 0.0,
        label = "Pitch Shift",
        unit = "st",
        doc = "Post-quantization transpose offset in semitones"
    )]
    pub pitch_shift: f32,
    #[parameter(
        min = 0.0,
        max = 1.0,
        default = 0.65,
        label = "Spread",
        doc = "Stereo pan width across chord harmony voices"
    )]
    pub spread: f32,
    #[parameter(
        min = 0.0,
        max = 1.0,
        default = 0.35,
        label = "Dry Lead",
        doc = "Center lead vocal level mixed beneath chord harmonies"
    )]
    pub dry: f32,
    #[parameter(
        min = -1.0,
        max = 1200.0,
        default = 0.0,
        label = "Reference Pitch",
        unit = "Hz",
        doc = "Optional known reference pitch of the incoming vocal in Hz (0 = auto-detect, < 0 = pre-pitched)"
    )]
    pub reference_pitch: f32,
    /// The `state`.
    pub state: PitchLockState,

    speed_smoother: ParameterSmoother,
    amount_smoother: ParameterSmoother,
    mix_smoother: ParameterSmoother,

    // Persistent cross-block YIN hop phase counter (`0..hop_size`)
    analysis_hop_counter: usize,
    detected_pitch_hz: f32,
    /// Continuously smoothed pitch (Hz) used to size the 2*T0 TD-PSOLA grain window without mid-grain step jumps.
    window_pitch_hz: f32,
    target_pitch_hz: f32,
    /// Previous detected period (in samples) for adaptive tau range narrowing.
    previous_tau: Option<NonZeroUsize>,

    // For pitch shifting & glottal-epoch-locked formant-preserving TD-PSOLA
    delay_buffer: Vec<f32>,
    write_pos: usize,
    total_written: u64,
    last_ring_channels: usize,
    last_frames_cap: usize,
    phase: f32,
    epoch_voices: alloc::boxed::Box<grain_psola::EpochVoiceBank>,
    voiced_smoother: ParameterSmoother,

    // Smoothed pitch shift in semitones for lead voice
    shift_smoother: ParameterSmoother,
    cached_ratio_semitones: f32,

    // Multi-voice harmony state for Chord mode (#chord)
    harmony_phases: [f32; MAX_HARMONY_VOICES],
    harmony_smoothers: [ParameterSmoother; MAX_HARMONY_VOICES],
    harmony_formant_state: [[f32; 2]; MAX_HARMONY_VOICES],

    // Active MIDI notes: `(note, channel, velocity)` fixed-size stack array (0 RT allocations)
    active_notes: [Option<(u8, u8, f32)>; MAX_ACTIVE_MIDI_NOTES],
    /// Per-channel pitch-bend offset in semitones (supports MPE glides & master pitch bend).
    channel_bend_semitones: [f32; 16],
    /// Most recent MIDI note triggered (retained across `NoteOff` for smooth Melody release tails).
    last_midi_note: Option<(u8, u8)>,

    // Simple state for formant preserving spectral tilt filter
    formant_filter_state: Vec<f32>,
    // Contiguous buffer for pitch detection
    contiguous_buffer: Vec<f32>,
    yin_buffer: Vec<f32>,
    last_smoother_sr: f32,
}

/// Smoothing time constant for `speed`, `amount`, and `mix` controls (2 ms).
const PITCH_LOCK_CONTROL_SMOOTH_SECS: f32 = 0.002;
/// Default smoothing time constant for pitch-shift and harmony smoothers (2 ms).
const PITCH_LOCK_SHIFT_SMOOTH_SECS: f32 = 0.002;
/// Smoothing time constant for voiced vs unvoiced sibilant dry-bypass crossfade (2.4 ms).
const PITCH_LOCK_VOICED_SMOOTH_SECS: f32 = 0.0024;
/// Smoothing time constant for TD-PSOLA window-period pitch tracking (~11.3 ms; `alpha ≈ 0.002` at 44.1 kHz).
const WINDOW_PITCH_SMOOTH_SECS: f32 = 0.0113;
/// Sample-rate change tolerance (Hz) triggering smoother retuning.
const PITCH_LOCK_SR_EPSILON_HZ: f32 = 0.5;
/// Maximum pre-allocated channel count for formant state and multichannel ring capacity.
#[cfg(feature = "std")]
const PITCH_LOCK_MAX_CHANNELS: usize = 16;
#[cfg(not(feature = "std"))]
const PITCH_LOCK_MAX_CHANNELS: usize = 2;
/// Per-channel causal ring-buffer duration (`220 ms`), exceeding `86 ms` PDC + `100 ms` max grain window across all channels.
const DELAY_RING_DURATION_SECS: f32 = 0.220;

/// Scales a `REFERENCE_SAMPLE_RATE` (`44.1 kHz`) one-pole coefficient to `sample_rate`.
#[inline]
fn scale_retune_alpha_for_sr(alpha_ref: f32, sample_rate: f32) -> f32 {
    let clamped = alpha_ref.clamp(1e-5, 0.9999);
    let sr = sample_rate.max(1.0);
    if (sr - REFERENCE_SAMPLE_RATE).abs() <= PITCH_LOCK_SR_EPSILON_HZ {
        clamped
    } else {
        (1.0 - libm::powf(1.0 - clamped, REFERENCE_SAMPLE_RATE / sr)).clamp(1e-6, 1.0)
    }
}

impl core::fmt::Debug for PitchLockNode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PitchLockNode")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl Default for PitchLockNode {
    fn default() -> Self {
        let max_samples = 40000; // For 192kHz stereo 100ms
        let window_size = scaled_analysis_window_size(REFERENCE_SAMPLE_RATE);
        let mut node = Self {
            speed: 0.5,
            amount: 1.0,
            mix: 1.0,
            root: 0.0,
            scale: 0.0,
            mode: 0.0,
            formant_preserve: 1.0,
            formant_shift: 0.0,
            pitch_shift: 0.0,
            spread: 0.65,
            dry: 0.35,
            reference_pitch: 0.0,
            state: PitchLockState::default(),
            speed_smoother: ParameterSmoother::new_with_time_constant_f32(
                0.5,
                PITCH_LOCK_CONTROL_SMOOTH_SECS,
                REFERENCE_SAMPLE_RATE,
            ),
            amount_smoother: ParameterSmoother::new_with_time_constant_f32(
                1.0,
                PITCH_LOCK_CONTROL_SMOOTH_SECS,
                REFERENCE_SAMPLE_RATE,
            ),
            mix_smoother: ParameterSmoother::new_with_time_constant_f32(
                1.0,
                PITCH_LOCK_CONTROL_SMOOTH_SECS,
                REFERENCE_SAMPLE_RATE,
            ),
            analysis_hop_counter: 0,
            detected_pitch_hz: 0.0,
            window_pitch_hz: 0.0,
            target_pitch_hz: 0.0,
            previous_tau: None,
            delay_buffer: vec![0.0; max_samples],
            write_pos: 0,
            total_written: 0,
            last_ring_channels: 0,
            last_frames_cap: 0,
            phase: 0.0,
            epoch_voices: grain_psola::EpochVoiceBank::new_boxed(),
            voiced_smoother: ParameterSmoother::new_with_time_constant_f32(
                0.0,
                PITCH_LOCK_VOICED_SMOOTH_SECS,
                REFERENCE_SAMPLE_RATE,
            ),
            shift_smoother: ParameterSmoother::new_with_time_constant_f32(
                0.0,
                PITCH_LOCK_SHIFT_SMOOTH_SECS,
                REFERENCE_SAMPLE_RATE,
            ),
            cached_ratio_semitones: 0.0,
            harmony_phases: [0.0, 0.25, 0.50, 0.75],
            harmony_smoothers: core::array::from_fn(|_| {
                ParameterSmoother::new_with_time_constant_f32(
                    0.0,
                    PITCH_LOCK_SHIFT_SMOOTH_SECS,
                    REFERENCE_SAMPLE_RATE,
                )
            }),
            harmony_formant_state: [[0.0; 2]; MAX_HARMONY_VOICES],
            active_notes: [None; MAX_ACTIVE_MIDI_NOTES],
            channel_bend_semitones: [0.0; 16],
            last_midi_note: None,
            formant_filter_state: vec![0.0; PITCH_LOCK_MAX_CHANNELS],
            contiguous_buffer: vec![0.0; window_size],
            yin_buffer: Vec::new(),
            last_smoother_sr: REFERENCE_SAMPLE_RATE,
        };
        node.activate_impl(192_000.0, 2048);
        node.activate_impl(f64::from(REFERENCE_SAMPLE_RATE), 2048);
        node
    }
}

/// Compute the analysis window size scaled to the given sample rate.
/// Maintains the same temporal window (~23ms) across all sample rates.
#[inline]
fn scaled_analysis_window_size(sample_rate: f32) -> usize {
    let scale = sample_rate / REFERENCE_SAMPLE_RATE;
    ((BASE_ANALYSIS_WINDOW_SIZE as f32 * scale) as usize).max(BASE_ANALYSIS_WINDOW_SIZE)
}

/// Compute the analysis hop size scaled to the given sample rate.
#[inline]
fn scaled_analysis_hop_size(sample_rate: f32) -> usize {
    let scale = sample_rate / REFERENCE_SAMPLE_RATE;
    ((BASE_ANALYSIS_HOP_SIZE as f32 * scale) as usize).max(BASE_ANALYSIS_HOP_SIZE)
}

/// Low-latency causal PDC delay (`36 ms`) for `pitch_shift >= -7 st` across `#scale`, `#melody`,
/// and `#chord` (covering `55 Hz` down `-5.7 st`, `82 Hz` down `-12 st`, and `>= 110 Hz` down `-18 st`
/// without clamping, and keeping `mode` switches glitch-free).
pub(super) const PITCH_LOCK_STANDARD_PDC_SECS: f32 = 0.036;
/// Extended sub-octave causal PDC delay (`86 ms`) for deep `pitch_shift < -7 st` (`-7..-24 st`),
/// covering `55..1,100 Hz` down `-24 st` across discrete constant-delay tiers (zero Doppler glide).
pub(super) const PITCH_LOCK_EXTENDED_PDC_SECS: f32 = 0.086;

/// Computes the exact discrete-tier causal PDC delay in sample frames for `(sample_rate, pitch_shift_st)`.
#[inline]
#[must_use]
pub(super) const fn pdc_delay_frames_for_shift(sample_rate: f32, pitch_shift_st: f32) -> usize {
    let sr = if sample_rate >= 8_000.0 {
        sample_rate
    } else {
        REFERENCE_SAMPLE_RATE
    };
    let clamped_st = if pitch_shift_st.is_finite() {
        pitch_shift_st
    } else {
        0.0
    };
    let secs = if clamped_st >= -7.0 {
        PITCH_LOCK_STANDARD_PDC_SECS
    } else {
        PITCH_LOCK_EXTENDED_PDC_SECS
    };
    let raw = (secs * sr) as usize;
    if raw > BASE_ANALYSIS_HOP_SIZE {
        raw
    } else {
        BASE_ANALYSIS_HOP_SIZE
    }
}

impl PitchLockNode {
    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        if self.mix > 0.0 {
            pdc_delay_frames_for_shift(self.last_smoother_sr, self.pitch_shift) as u32
        } else {
            0
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        use crate::data_model::NodeState;
        self.state.get_parameter(name)
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) {
        use crate::data_model::NodeState;
        if let Some(v) = value.as_control() {
            if !v.is_finite() {
                return;
            }
            match name {
                "speed" | "retune" => {
                    self.speed = v.clamp(0.0, 1.0);
                    if self.total_written == 0 {
                        self.speed_smoother.set_immediate(self.speed);
                    } else {
                        self.speed_smoother.set_target(self.speed);
                    }
                }
                "amount" => {
                    self.amount = v.clamp(0.0, 1.0);
                    if self.total_written == 0 {
                        self.amount_smoother.set_immediate(self.amount);
                    } else {
                        self.amount_smoother.set_target(self.amount);
                    }
                }
                "mix" => {
                    self.mix = v.clamp(0.0, 1.0);
                    if self.total_written == 0 {
                        self.mix_smoother.set_immediate(self.mix);
                    } else {
                        self.mix_smoother.set_target(self.mix);
                    }
                }
                "root" | "key" => self.root = f32::from((v.clamp(0.0, 127.0) as u8) % 12),
                "scale" => {
                    self.scale = f32::from(
                        (v.clamp(0.0, f32::from(MAX_PITCH_LOCK_SCALE_INDEX)) as u8)
                            .min(MAX_PITCH_LOCK_SCALE_INDEX),
                    );
                }
                "mode" => self.mode = f32::from((v.clamp(0.0, 2.0) as u8).min(2)),
                "formant_preserve" => self.formant_preserve = if v > 0.5 { 1.0 } else { 0.0 },
                "formant_shift" | "formant" => self.formant_shift = v.clamp(-12.0, 12.0),
                "pitch_shift" | "transpose" => self.pitch_shift = v.clamp(-24.0, 24.0),
                "spread" | "width" => self.spread = v.clamp(0.0, 1.0),
                "dry" => self.dry = v.clamp(0.0, 1.0),
                "reference_pitch" | "base_pitch" => {
                    self.reference_pitch = v.clamp(-1.0, 1200.0);
                    if self.reference_pitch > 20.0 && self.detected_pitch_hz <= 0.0 {
                        self.detected_pitch_hz = self.reference_pitch;
                    }
                }
                _ => {}
            }
        }
        self.state.set_parameter(name, value);
    }

    #[inline]
    fn refresh_cached_ratio_semitones(&mut self) {
        self.cached_ratio_semitones = if self.detected_pitch_hz > 0.0 && self.target_pitch_hz > 0.0
        {
            crate::constants::SEMITONES_PER_OCTAVE
                * libm::log2f(self.target_pitch_hz / self.detected_pitch_hz)
        } else {
            self.state.pitch_shift
        };
    }

    #[inline]
    fn sync_state_from_fields(&mut self) {
        self.speed = finite_or(self.speed, 0.5).clamp(0.0, 1.0);
        self.amount = finite_or(self.amount, 1.0).clamp(0.0, 1.0);
        self.mix = finite_or(self.mix, 1.0).clamp(0.0, 1.0);
        self.root = finite_or(self.root, 0.0);
        self.scale = finite_or(self.scale, 0.0);
        self.mode = finite_or(self.mode, 0.0);
        self.formant_preserve = finite_or(self.formant_preserve, 1.0);
        self.formant_shift = finite_or(self.formant_shift, 0.0).clamp(-12.0, 12.0);
        self.pitch_shift = finite_or(self.pitch_shift, 0.0).clamp(-24.0, 24.0);
        self.spread = finite_or(self.spread, 0.65).clamp(0.0, 1.0);
        self.dry = finite_or(self.dry, 0.35).clamp(0.0, 1.0);
        self.reference_pitch = finite_or(self.reference_pitch, 0.0).clamp(-1.0, 1200.0);

        self.state.speed = self.speed;
        self.state.amount = self.amount;
        self.state.mix = self.mix;
        self.state.root = (self.root.clamp(0.0, 127.0) as u8) % 12;
        self.state.scale = (self.scale.clamp(0.0, f32::from(MAX_PITCH_LOCK_SCALE_INDEX)) as u8)
            .min(MAX_PITCH_LOCK_SCALE_INDEX);
        self.state.mode = (self.mode.clamp(0.0, 2.0) as u8).min(2);
        self.state.formant_preserve = self.formant_preserve > 0.5;
        self.state.formant_shift = self.formant_shift;
        self.state.pitch_shift = self.pitch_shift;
        self.state.spread = self.spread;
        self.state.dry = self.dry;
        self.state.reference_pitch = self.reference_pitch;
        if self.state.reference_pitch > 20.0 && self.detected_pitch_hz <= 0.0 {
            self.detected_pitch_hz = self.state.reference_pitch;
            self.target_pitch_hz = self.resolve_target_pitch_hz(self.detected_pitch_hz);
        }
        self.refresh_cached_ratio_semitones();

        self.speed_smoother.set_target(self.state.speed);
        self.amount_smoother.set_target(self.state.amount);
        self.mix_smoother.set_target(self.state.mix);
    }

    /// Returns the number of actively held MIDI notes.
    #[must_use]
    pub fn active_note_count(&self) -> usize {
        self.active_notes.iter().filter(|s| s.is_some()).count()
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    fn retune_control_smoothers(&mut self, sample_rate: f32) {
        let sr = sample_rate.max(1.0);
        if (sample_rate - self.last_smoother_sr).abs() > PITCH_LOCK_SR_EPSILON_HZ {
            self.previous_tau = None;
        }
        self.last_smoother_sr = sample_rate;
        self.speed_smoother
            .set_alpha_from_time_constant_f32(PITCH_LOCK_CONTROL_SMOOTH_SECS, sr);
        self.amount_smoother
            .set_alpha_from_time_constant_f32(PITCH_LOCK_CONTROL_SMOOTH_SECS, sr);
        self.mix_smoother
            .set_alpha_from_time_constant_f32(PITCH_LOCK_CONTROL_SMOOTH_SECS, sr);
        self.voiced_smoother
            .set_alpha_from_time_constant_f32(PITCH_LOCK_VOICED_SMOOTH_SECS, sr);
        self.shift_smoother
            .set_alpha_from_time_constant_f32(PITCH_LOCK_SHIFT_SMOOTH_SECS, sr);
        for harmony in &mut self.harmony_smoothers {
            harmony.set_alpha_from_time_constant_f32(PITCH_LOCK_SHIFT_SMOOTH_SECS, sr);
        }
    }

    /// Zero-allocation ring-buffer geometry reset on channel-count or capacity transitions.
    fn reset_ring_geometry(&mut self, channels: usize, frames_cap: usize) {
        self.delay_buffer.fill(0.0);
        self.formant_filter_state.fill(0.0);
        self.harmony_formant_state = [[0.0; 2]; MAX_HARMONY_VOICES];
        self.write_pos = 0;
        self.total_written = 0;
        self.analysis_hop_counter = 0;
        self.previous_tau = None;
        self.epoch_voices.reset();
        self.last_ring_channels = channels;
        self.last_frames_cap = frames_cap;
    }

    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::sample_rate_f32(sample_rate).clamp(8_000.0, 192_000.0);
        let frames_per_channel = ((sr * DELAY_RING_DURATION_SECS) as usize).max(2048);
        let max_samples = frames_per_channel
            .saturating_mul(PITCH_LOCK_MAX_CHANNELS)
            .max(64);
        let prev_delay_len = self.delay_buffer.len();
        self.delay_buffer.resize(max_samples, 0.0);
        self.formant_filter_state
            .resize(PITCH_LOCK_MAX_CHANNELS, 0.0);
        if self.delay_buffer.len() != prev_delay_len && self.total_written > 0 {
            self.reset_ring_geometry(0, 0);
        }

        let window_size = scaled_analysis_window_size(sr);
        let hop_size = scaled_analysis_hop_size(sr);
        let max_tau = ((sr / 40.0) as usize).max(window_size);
        self.yin_buffer.resize(max_tau + 2, 0.0);
        self.contiguous_buffer.resize(window_size, 0.0);
        self.analysis_hop_counter = self.analysis_hop_counter.min(hop_size.saturating_sub(1));
        self.retune_control_smoothers(sr);
    }

    /// Clears pitch-detection history, the shifter delay line, phase and
    /// formant filter memory, and snaps parameter smoothers to their targets.
    pub fn reset_impl(&mut self) {
        self.speed_smoother
            .set_immediate(self.speed_smoother.target);
        self.amount_smoother
            .set_immediate(self.amount_smoother.target);
        self.mix_smoother.set_immediate(self.mix_smoother.target);
        self.voiced_smoother.set_immediate(0.0);
        self.shift_smoother.set_immediate(0.0);
        self.cached_ratio_semitones = 0.0;

        for s in &mut self.harmony_smoothers {
            s.set_immediate(0.0);
        }
        self.harmony_phases = [0.0, 0.25, 0.50, 0.75];
        self.active_notes = [None; MAX_ACTIVE_MIDI_NOTES];
        self.channel_bend_semitones = [0.0; 16];
        self.last_midi_note = None;

        self.detected_pitch_hz = 0.0;
        self.window_pitch_hz = 0.0;
        self.target_pitch_hz = 0.0;
        self.phase = 0.0;

        self.reset_ring_geometry(0, 0);
        self.contiguous_buffer.fill(0.0);
        self.yin_buffer.fill(0.0);
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub(crate) fn process(
        &mut self,
        inputs: PitchLockNodeInputs,
        outputs: &mut PitchLockNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) {
        let channels = ctx.channels.clamp(1, PITCH_LOCK_MAX_CHANNELS);
        let mut out_buf = pool.get_audio_buffer_zeroed(frames, channels);

        let _guard = crate::dsp::ScopedFlushDenormal::new();

        if let Some(midi_buf) = inputs.midi {
            for &ev in midi_buf.iter() {
                self.handle_midi_event_impl(ev);
            }
            pool.return_midi_buffer(midi_buf);
        }

        let Some(in_buf) = inputs.r#in else {
            outputs.set_out(out_buf, pool);
            return;
        };
        self.sync_state_from_fields();

        let in_raw = in_buf.as_raw();
        let in_channels = in_buf.channels();
        if in_channels == 0 || in_raw.len() < frames.saturating_mul(in_channels) {
            outputs.set_out(out_buf, pool);
            return;
        }
        let out_raw = out_buf.as_raw_mut();

        let mut delay_buffer_len = self.delay_buffer.len();
        let sample_rate =
            crate::fast_math::sample_rate_f32(ctx.sample_rate).clamp(8_000.0, 192_000.0);
        if (sample_rate - self.last_smoother_sr).abs() > PITCH_LOCK_SR_EPSILON_HZ {
            self.retune_control_smoothers(sample_rate);
        }

        // Resize delay & analysis buffers within pre-allocated capacity (0 RT allocs) or off-RT.
        #[cfg(feature = "std")]
        let in_rt = crate::safety::is_in_real_time_context();
        #[cfg(not(feature = "std"))]
        let in_rt = false;
        let needed_delay = ((sample_rate * DELAY_RING_DURATION_SECS) as usize)
            .max(2048)
            .saturating_mul(channels)
            .max(64);
        if delay_buffer_len < needed_delay
            && (needed_delay <= self.delay_buffer.capacity() || !in_rt)
        {
            self.delay_buffer.resize(needed_delay, 0.0);
            delay_buffer_len = self.delay_buffer.len();
        }
        let target_window = scaled_analysis_window_size(sample_rate);
        if self.contiguous_buffer.len() != target_window
            && (target_window <= self.contiguous_buffer.capacity() || !in_rt)
        {
            self.contiguous_buffer.resize(target_window, 0.0);
        }
        let window_size = self.contiguous_buffer.len();
        if window_size == 0 {
            outputs.set_out(out_buf, pool);
            return;
        }

        let hop_size = scaled_analysis_hop_size(sample_rate).max(1);
        if self.analysis_hop_counter >= hop_size {
            self.analysis_hop_counter %= hop_size;
        }
        let current_pdc_frames = pdc_delay_frames_for_shift(sample_rate, self.state.pitch_shift);
        let current_pdc_delay = current_pdc_frames as f32;
        let is_chord_mode = self.state.mode == PITCH_LOCK_MODE_CHORD;
        let preserve_formants = self.state.formant_preserve;
        let win_alpha = 1.0 - libm::expf(-1.0 / (WINDOW_PITCH_SMOOTH_SECS * sample_rate.max(1.0)));
        let speed_settled = self.speed_smoother.is_settled();
        let settled_shift_alpha = if speed_settled {
            scale_retune_alpha_for_sr((0.35 * self.speed_smoother.current).max(0.002), sample_rate)
        } else {
            0.0
        };
        let settled_harm_alpha = if speed_settled && is_chord_mode {
            scale_retune_alpha_for_sr((0.25 * self.speed_smoother.current).max(0.002), sample_rate)
        } else {
            0.0
        };
        let frames_cap = delay_buffer_len / channels;
        if frames_cap == 0 {
            outputs.set_out(out_buf, pool);
            return;
        }
        if (self.last_ring_channels != 0 && self.last_ring_channels != channels)
            || (self.last_frames_cap != 0 && self.last_frames_cap != frames_cap)
        {
            self.reset_ring_geometry(channels, frames_cap);
        } else {
            self.last_ring_channels = channels;
            self.last_frames_cap = frames_cap;
        }
        let clamped_formant = self.state.formant_shift.clamp(-12.0, 12.0);
        let formant_shift_zero = clamped_formant.abs() < 1.0e-4;
        let r_formant = if clamped_formant.abs() < 1.0e-6 {
            1.0
        } else {
            crate::fast_math::semitone_ratio(clamped_formant)
        };
        let controls_settled =
            speed_settled && self.amount_smoother.is_settled() && self.mix_smoother.is_settled();
        let fixed_speed = self.speed_smoother.current;
        let fixed_amount = self.amount_smoother.current;
        let fixed_mix = self.mix_smoother.current;

        for i in 0..frames {
            let (speed, amount, mix) = if controls_settled {
                (fixed_speed, fixed_amount, fixed_mix)
            } else {
                (
                    self.speed_smoother.process(),
                    self.amount_smoother.process(),
                    self.mix_smoother.process(),
                )
            };

            let write_slot = (self.total_written % (frames_cap as u64)) as usize;
            for c in 0..channels {
                let in_c = c.min(in_channels - 1);
                self.delay_buffer[write_slot * channels + c] =
                    finite_or(in_raw[i * in_channels + in_c], 0.0);
            }
            self.write_pos = if write_slot + 1 < frames_cap {
                write_slot + 1
            } else {
                0
            };
            self.total_written = self.total_written.wrapping_add(1);
            let tw_rem = self.write_pos;

            let run_analysis = self.analysis_hop_counter == 0;
            self.analysis_hop_counter += 1;
            if self.analysis_hop_counter >= hop_size {
                self.analysis_hop_counter = 0;
            }

            if run_analysis {
                grain_psola::fill_pdc_aligned_analysis_window(
                    &self.delay_buffer,
                    channels,
                    self.total_written,
                    current_pdc_frames,
                    &mut self.contiguous_buffer,
                );

                // Early exit: skip pitch detection when the PDC-aligned window is quiet.
                let rms = Self::slice_rms(&self.contiguous_buffer);

                if rms > SILENCE_RMS_THRESHOLD {
                    let pitch = Self::detect_pitch_with_scratch(
                        &self.contiguous_buffer,
                        sample_rate,
                        &mut self.yin_buffer,
                        &mut self.epoch_voices.yin_scratch,
                        self.previous_tau,
                        self.state.reference_pitch,
                    );
                    let valid_pitch = pitch.filter(|&p| {
                        p > 55.0
                            && p < 1100.0
                            && (self.state.reference_pitch <= 20.0
                                || (p >= self.state.reference_pitch * 0.5
                                    && p <= self.state.reference_pitch * 2.0))
                    });
                    let voiced_target = grain_psola::classify_voiced_target(
                        &self.contiguous_buffer,
                        sample_rate,
                        rms,
                        SILENCE_RMS_THRESHOLD,
                        valid_pitch.is_some(),
                    );
                    self.voiced_smoother.set_target(voiced_target);
                    if let Some(p) = valid_pitch {
                        self.detected_pitch_hz = p;
                        self.target_pitch_hz = self.resolve_target_pitch_hz(self.detected_pitch_hz);
                        self.refresh_cached_ratio_semitones();
                        let tau = (sample_rate / self.detected_pitch_hz) as usize;
                        self.previous_tau = NonZeroUsize::new(tau);
                    } else {
                        self.previous_tau = None;
                        if self.state.reference_pitch > 20.0 && voiced_target > 0.5 {
                            self.detected_pitch_hz = self.state.reference_pitch;
                            self.target_pitch_hz =
                                self.resolve_target_pitch_hz(self.detected_pitch_hz);
                            self.refresh_cached_ratio_semitones();
                        }
                    }
                } else if self.state.reference_pitch > 20.0 {
                    self.detected_pitch_hz = self.state.reference_pitch;
                    self.target_pitch_hz = self.resolve_target_pitch_hz(self.detected_pitch_hz);
                    self.refresh_cached_ratio_semitones();
                }
            } else if self.detected_pitch_hz > 0.0 && self.state.mode == PITCH_LOCK_MODE_MELODY {
                self.target_pitch_hz = self.resolve_target_pitch_hz(self.detected_pitch_hz);
                self.refresh_cached_ratio_semitones();
            }

            let voiced_mix = self.voiced_smoother.process();
            let shift_alpha = if speed_settled {
                settled_shift_alpha
            } else {
                scale_retune_alpha_for_sr((0.35 * speed).max(0.002), sample_rate)
            };
            let smoothed_shift = self.calculate_shift_with_alpha(amount, shift_alpha);
            let (lead_phase_data, nominal_varispeed_delay) = if preserve_formants {
                self.smooth_window_pitch_hz(win_alpha);
                ((0.0, 0.0, 0.0, 0.0), 0.0)
            } else {
                let pd = self.update_phase_varispeed(smoothed_shift, sample_rate, win_alpha);
                (
                    pd,
                    varispeed_nominal_delay(self.window_pitch_hz, sample_rate),
                )
            };
            let lead_epoch_opt = preserve_formants.then(|| {
                self.epoch_voices
                    .lead
                    .step_frame(&grain_psola::EpochStepParams {
                        delay_buffer: &self.delay_buffer,
                        channels,
                        frames_cap,
                        total_written: self.total_written,
                        total_written_rem: tw_rem,
                        sample_rate,
                        window_pitch_hz: self.window_pitch_hz,
                        shift_semitones: smoothed_shift,
                        r_formant,
                        formant_shift_zero,
                        pdc_delay_frames: current_pdc_delay,
                        ensemble_offset_samples: 0.0,
                    })
            });

            if is_chord_mode {
                let (chord_midis, voice_count) =
                    self.collect_chord_target_midis(self.detected_pitch_hz);
                let current_midi = if self.detected_pitch_hz > 0.0 {
                    crate::constants::SEMITONES_PER_OCTAVE
                        * (self.detected_pitch_hz / crate::constants::DEFAULT_REFERENCE_FREQUENCY)
                            .fast_log2()
                        + crate::constants::A4_MIDI_NOTE
                } else {
                    60.0
                };

                let mut harmony_l = 0.0f32;
                let mut harmony_r = 0.0f32;
                let alpha = if speed_settled {
                    settled_harm_alpha
                } else {
                    scale_retune_alpha_for_sr((0.25 * speed).max(0.002), sample_rate)
                };
                let is_stereo = channels > 1;
                let eff_spread = if is_stereo { self.state.spread } else { 0.0 };

                for (v, &chord_midi) in chord_midis.iter().enumerate().take(voice_count) {
                    let shift_st = if self.detected_pitch_hz > 0.0 {
                        (chord_midi - current_midi) * amount
                    } else {
                        0.0
                    };
                    self.harmony_smoothers[v].alpha = alpha;
                    self.harmony_smoothers[v].set_target(shift_st);
                    let v_shift = self.harmony_smoothers[v].process();
                    let ensemble_offset = (v as f32) * (29.0 / REFERENCE_SAMPLE_RATE) * sample_rate;

                    let pan_pos = if voice_count > 1 {
                        ((v as f32 / (voice_count - 1) as f32) * 2.0 - 1.0) * eff_spread
                    } else {
                        0.0
                    };
                    let angle = (pan_pos + 1.0) * 0.25 * core::f32::consts::PI;
                    let gain_l = crate::fast_math::trig::fast_cos(angle);
                    let gain_r = if is_stereo {
                        crate::fast_math::trig::fast_sin(angle)
                    } else {
                        0.0
                    };

                    let (voice_l, voice_r) = if preserve_formants {
                        let h_frame = self.epoch_voices.harmony[v].step_frame(
                            &grain_psola::EpochStepParams {
                                delay_buffer: &self.delay_buffer,
                                channels,
                                frames_cap,
                                total_written: self.total_written,
                                total_written_rem: tw_rem,
                                sample_rate,
                                window_pitch_hz: self.window_pitch_hz,
                                shift_semitones: v_shift,
                                r_formant,
                                formant_shift_zero,
                                pdc_delay_frames: current_pdc_delay,
                                ensemble_offset_samples: ensemble_offset,
                            },
                        );
                        let out_l =
                            h_frame.render_channel(&self.delay_buffer, channels, 0, voiced_mix);
                        let out_r = if is_stereo {
                            h_frame.render_channel(&self.delay_buffer, channels, 1, voiced_mix)
                        } else {
                            0.0
                        };
                        (out_l, out_r)
                    } else {
                        let (d1, d2, w1, w2) = Self::step_grain_phase(
                            &mut self.harmony_phases[v],
                            v_shift,
                            self.window_pitch_hz,
                            sample_rate,
                        );
                        let prev_wp = if self.write_pos > 0 {
                            self.write_pos - 1
                        } else {
                            frames_cap - 1
                        };
                        let pdc_delay = current_pdc_delay;
                        let harm_pad = (pdc_delay - nominal_varispeed_delay).max(0.0);
                        let eff_d1 = d1 + harm_pad + ensemble_offset;
                        let eff_d2 = d2 + harm_pad + ensemble_offset;
                        let dry_off = pdc_delay + ensemble_offset;
                        let buf = &self.delay_buffer;
                        let raw_l = Self::get_delayed_sample(buf, prev_wp, channels, 0, eff_d1)
                            * w1
                            + Self::get_delayed_sample(buf, prev_wp, channels, 0, eff_d2) * w2;
                        let wet_l = Self::apply_formant_tilt(
                            raw_l,
                            &mut self.harmony_formant_state[v][0],
                            v_shift,
                            self.state.formant_shift,
                            false,
                            sample_rate,
                        );
                        let dry_l = Self::get_delayed_sample(buf, prev_wp, channels, 0, dry_off);
                        let out_l = dry_l * (1.0 - voiced_mix) + wet_l * voiced_mix;
                        let out_r = if is_stereo {
                            let raw_r = Self::get_delayed_sample(buf, prev_wp, channels, 1, eff_d1)
                                * w1
                                + Self::get_delayed_sample(buf, prev_wp, channels, 1, eff_d2) * w2;
                            let wet_r = Self::apply_formant_tilt(
                                raw_r,
                                &mut self.harmony_formant_state[v][1],
                                v_shift,
                                self.state.formant_shift,
                                false,
                                sample_rate,
                            );
                            let dry_r =
                                Self::get_delayed_sample(buf, prev_wp, channels, 1, dry_off);
                            dry_r * (1.0 - voiced_mix) + wet_r * voiced_mix
                        } else {
                            0.0
                        };
                        (out_l, out_r)
                    };

                    harmony_l += voice_l * gain_l;
                    if is_stereo {
                        harmony_r += voice_r * gain_r;
                    }
                }

                let norm = if voice_count > 0 {
                    1.0 / (voice_count as f32).fast_sqrt()
                } else {
                    0.0
                };
                harmony_l *= norm;
                harmony_r *= norm;

                let prev_wp_dry = if self.write_pos > 0 {
                    self.write_pos - 1
                } else {
                    frames_cap - 1
                };
                for c in 0..channels {
                    let in_c = c.min(in_channels - 1);
                    let in_sample = finite_or(in_raw[i * in_channels + in_c], 0.0);
                    if mix <= 1.0e-5 && self.mix <= 1.0e-5 {
                        out_raw[i * channels + c] = in_sample;
                        continue;
                    }
                    let pdc_delay = current_pdc_delay;
                    let (lead_wet, aligned_dry) = if let Some(ref ep_frame) = lead_epoch_opt {
                        let (raw_wet, dry, passthrough) =
                            ep_frame.render_channel_and_dry(&self.delay_buffer, channels, c);
                        let eff_wet = if passthrough || voiced_mix <= 1.0e-4 {
                            dry
                        } else if voiced_mix >= 1.0 - 1.0e-4 {
                            raw_wet
                        } else {
                            dry * (1.0 - voiced_mix) + raw_wet * voiced_mix
                        };
                        (eff_wet, dry)
                    } else {
                        (
                            self.process_channel_varispeed(
                                in_sample,
                                (c, channels),
                                lead_phase_data,
                                smoothed_shift,
                                (voiced_mix, nominal_varispeed_delay, 1.0),
                            ),
                            Self::get_delayed_sample(
                                &self.delay_buffer,
                                prev_wp_dry,
                                channels,
                                c,
                                pdc_delay,
                            ),
                        )
                    };
                    let harm = if c % 2 == 1 { harmony_r } else { harmony_l };
                    let combined_wet =
                        lead_wet * self.state.dry + harm * (1.0 - self.state.dry * 0.5);
                    out_raw[i * channels + c] = aligned_dry * (1.0 - mix) + combined_wet * mix;
                }
            } else if channels == 2
                && let Some(ref ep_frame) = lead_epoch_opt
                && (mix > 1.0e-5 || self.mix > 1.0e-5)
                && !(self.state.reference_pitch < 0.0
                    && self.state.mode == PITCH_LOCK_MODE_MELODY
                    && smoothed_shift.abs() < 1e-4
                    && formant_shift_zero)
            {
                let (out_l, out_r) =
                    ep_frame.render_stereo_mixed(&self.delay_buffer, voiced_mix, mix);
                let base_out = i * 2;
                out_raw[base_out] = out_l;
                out_raw[base_out + 1] = out_r;
            } else {
                let prev_wp_dry = if self.write_pos > 0 {
                    self.write_pos - 1
                } else {
                    frames_cap - 1
                };
                let pdc_delay = current_pdc_delay;
                for c in 0..channels {
                    let in_c = c.min(in_channels - 1);
                    let in_sample = finite_or(in_raw[i * in_channels + in_c], 0.0);
                    let sample_idx = i * channels + c;
                    out_raw[sample_idx] = if mix <= 1.0e-5 && self.mix <= 1.0e-5 {
                        in_sample
                    } else if let Some(ref ep_frame) = lead_epoch_opt {
                        if self.state.reference_pitch < 0.0
                            && self.state.mode == PITCH_LOCK_MODE_MELODY
                            && smoothed_shift.abs() < 1e-4
                            && formant_shift_zero
                        {
                            Self::get_delayed_sample(
                                &self.delay_buffer,
                                prev_wp_dry,
                                channels,
                                c,
                                pdc_delay,
                            )
                        } else {
                            let (raw_wet, aligned_dry, passthrough) =
                                ep_frame.render_channel_and_dry(&self.delay_buffer, channels, c);
                            let wet = if passthrough || voiced_mix <= 1.0e-4 {
                                aligned_dry
                            } else if voiced_mix >= 1.0 - 1.0e-4 {
                                raw_wet
                            } else {
                                aligned_dry * (1.0 - voiced_mix) + raw_wet * voiced_mix
                            };
                            aligned_dry * (1.0 - mix) + wet * mix
                        }
                    } else {
                        self.process_channel_varispeed(
                            in_sample,
                            (c, channels),
                            lead_phase_data,
                            smoothed_shift,
                            (voiced_mix, nominal_varispeed_delay, mix),
                        )
                    };
                }
            }
        }

        outputs.set_out(out_buf, pool);
    }
}

mod grain_psola;
mod yin_and_scales;

#[cfg(test)]
mod tests;
