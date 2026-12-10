use alloc::{boxed::Box, vec, vec::Vec};
#[cfg(test)]
use core::f32::consts::PI;

use audio_engine_macros::audio_node;
use num_complex::Complex;

use crate::{
    fast_math::FastMathExt,
    graph::{AudioBufferPool, ProcessContext},
    resample::{Downsampler, OversampleMode},
};

mod midi;

const EMBEDDED_BUILD: bool = cfg!(any(target_os = "none", feature = "embedded-dsp"));
pub(super) const TABLE_SIZE: usize = 2048;
pub(super) const NUM_TABLES: usize = 4;
/// Initial capacity for mono input oversampling buffer.
const INITIAL_MONO_IN_FRAMES: usize = if EMBEDDED_BUILD { 512 } else { 16384 };
/// Initial capacity for mono output oversampling buffer.
const INITIAL_MONO_OUT_FRAMES: usize = if EMBEDDED_BUILD { 256 } else { 8192 };
/// Threshold below which a spectral magnitude is considered silent.
pub(super) const MAGNITUDE_EPSILON: f32 = 1e-6;
/// Minimum change in morph position before recomputing spectral cache.
pub(super) const MORPH_CACHE_THRESHOLD: f32 = 0.001;
/// Default morph position (`0.35` blends warm 16-harmonic saw with odd harmonics instead of a pure sine).
const DEFAULT_MORPH: f32 = 0.35;
/// Minimum frequency magnitude (Hz) treated as an active oscillating pitch in continuous mode.
const MIN_ACTIVE_FREQ_HZ: f32 = 1.0e-3;
/// Raised-cosine gate ramp duration (seconds) preventing continuous-mode cold-start and `0 Hz` steps.
const FREQ_GATE_RAMP_SECS: f32 = 0.0015;
/// Consecutive near-zero frequency samples required before closing the continuous-mode gate.
const ZERO_FREQ_HOLD_SAMPLES: u32 = 16;
const GATE_CLOSED: f32 = 0.0;
const GATE_OPEN: f32 = 1.0;
const HALF_SCALE: f32 = 0.5;
const OVERSAMPLE_FACTOR: usize = 2;
/// Number of complex bins produced by a 2048-point complex FFT.
pub(super) const FFT_NUM_BINS: usize = TABLE_SIZE;

mod multi_frame;
mod poly;
mod spectral;
mod state;

/// Pre-computed off-RT multi-frame wavetable payload swapped into [`WavetableNode`] in O(1) with
/// zero audio-thread FFTs or heap allocations via [`crate::graph::GraphMessage::Custom`].
#[derive(Debug, Clone)]
pub struct PreparedWavetable {
    pub multi_frame: Option<MultiFrameWavetable>,
    pub flat_table: alloc::sync::Arc<alloc::vec::Vec<f32>>,
}

/// Builds a [`PreparedWavetable`] off the real-time audio thread (performing windowing, FFT/IFFT
/// phase normalization, and frame flattening ahead of time).
#[must_use]
pub fn prepare_wavetable_off_rt(
    data: alloc::sync::Arc<alloc::vec::Vec<f32>>,
    custom_table_size: usize,
    window: WavetableWindow,
) -> PreparedWavetable {
    let frame_size = if custom_table_size == 0 {
        TABLE_SIZE
    } else {
        custom_table_size
    };
    if data.len() > frame_size {
        let mf = MultiFrameWavetable::from_sample(&data, frame_size, window, true);
        let flat = alloc::sync::Arc::new(mf.to_flattened_samples());
        PreparedWavetable {
            multi_frame: Some(mf),
            flat_table: flat,
        }
    } else {
        PreparedWavetable {
            multi_frame: None,
            flat_table: data,
        }
    }
}

pub use multi_frame::{MultiFrameWavetable, WavetableWindow, WindowFunction};
pub use poly::{MAX_WT_POLY_VOICES, WavetablePolyVoice};
use spectral::WaveSampleQuery;
pub use spectral::Wavetables;
#[cfg(test)]
use spectral::{lerp_phase, render_spectral_sample};
pub use state::WavetableState;

#[derive(Debug)]
#[audio_node]
#[node(
    name = "Wavetable",
    doc = "docs/modules/wavetable.md",
    source,
    manual_state
)]
#[inputs(
    freq(
        Audio,
        Control,
        min = 0.0,
        max = 20000.0,
        default = 110.0,
        unit = "Hz",
        doc = "Frequency (Hz)"
    ),
    morph(Audio, Control, default = 0.35, doc = "Wave Morph (0.0 - 1.0)"),
    oversample(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        integer,
        doc = "Oversample (0=Off, 1=On)"
    ),
    custom_table(Asset, doc = "Custom 3D Wavetable Data"),
    custom_table_size(
        Control,
        min = 256.0,
        max = 8192.0,
        default = 2048.0,
        integer,
        doc = "Custom Frame Size"
    ),
    spectral_morph(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        integer,
        doc = "Spectral Morph (0=Linear, 1=Spectral)"
    ),
    unison(
        Control,
        default = 1.0,
        min = 1.0,
        max = 8.0,
        integer,
        doc = "Unison Voices"
    ),
    spread(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Stereo Spread"),
    detune(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Detune Amount"),
    midi(Midi, doc = "MIDI Input"),
    midi_controlled(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        integer,
        doc = "MIDI Envelope Controlled (0=Continuous, 1=MIDI Gated)"
    ),
    window(
        Control,
        enum_type = WindowFunction,
        default = 1.0,
        doc = "Window Function (0=Rect, 1=Hann, 2=Blackman, 3=Hamming)"
    )
)]
#[outputs(out(Audio, required, doc = "Audio Output"))]
pub struct WavetableNode {
    pub phase: f32,
    pub freq: f32,
    pub morph: f32,
    pub oversample: f32,
    pub tables: Wavetables,
    pub custom_table: Option<alloc::sync::Arc<alloc::vec::Vec<f32>>>,
    pub custom_table_size: f32,
    pub window: f32,
    pub output_downsamplers: Vec<Downsampler>,
    pub mono_in_buf: Vec<f32>,
    pub mono_out_buf: Vec<f32>,
    /// Loaded multi-frame wavetable data.
    pub multi_frame: Option<MultiFrameWavetable>,
    /// Pre-allocated complex FFT buffer for frame A.
    pub fft_buf_a: Vec<Complex<f32>>,
    /// Pre-allocated complex FFT buffer for frame B.
    pub fft_buf_b: Vec<Complex<f32>>,
    /// Cached spectral magnitudes for current morph interpolation.
    pub cached_magnitudes: Vec<f32>,
    /// Cached spectral phases for current morph interpolation.
    pub cached_phases: Vec<f32>,
    /// Cached Cartesian real Fourier coefficients for spectral morph (`mag * cos(phase)`).
    pub cached_spec_re: Vec<f32>,
    /// Cached Cartesian imaginary Fourier coefficients for spectral morph (`mag * sin(phase)`).
    pub cached_spec_im: Vec<f32>,
    /// Cached real Fourier coefficients for band-limited linear morph interpolation.
    pub cached_lin_re: Vec<f32>,
    /// Cached imaginary Fourier coefficients for band-limited linear morph interpolation.
    pub cached_lin_im: Vec<f32>,
    /// Pre-allocated complex IFFT work buffer for settled band-limited wavetable synthesis.
    pub ifft_scratch: Vec<Complex<f32>>,
    /// Settled band-limited 2048-point time-domain wavetable cycle for O(1) Hermite playback.
    pub settled_wave_frame: Vec<f32>,
    /// Harmonic limit baked into `settled_wave_frame` (`usize::MAX` when invalidated).
    pub settled_max_harmonic: usize,
    /// Morph position baked into `settled_wave_frame`.
    pub settled_morph_pos: f32,
    /// Spectral blend baked into `settled_wave_frame`.
    pub settled_spectral_blend: f32,
    /// Last morph position used for spectral cache.
    pub cached_morph_pos: f32,
    /// Last `(frame_a_idx, frame_b_idx)` pair FFT-transformed in `fft_buf_a` / `fft_buf_b`.
    pub cached_frame_pair: (usize, usize),
    /// Pointer identity of `custom_table` when `fft_buf_a` / `fft_buf_b` were last populated.
    pub cached_custom_ptr: usize,
    /// Highest non-zero harmonic bin across the cached `(frame_a, frame_b)` FFT pair.
    pub cached_pair_max_harmonic: usize,
    /// Whether polar/Cartesian spectral morph caches match `cached_morph_pos`.
    pub cached_polar_valid: bool,
    /// Whether spectral morphing is enabled (from input).
    pub spectral_morph_amount: f32,
    pub unison: f32,
    pub spread: f32,
    pub voice_phases: [f32; 8],
    pub env: crate::dsp::LiteEnvelope,
    pub midi_controlled: f32,
    pub midi_note_driven: bool,
    pub pending_midi: Box<heapless::Vec<crate::events::TimedMidiEvent, 256>>,
    /// Pre-allocated heap scratch for zero-allocation, low-stack (`< 1 KiB`) MIDI sub-block slicing.
    pub midi_slicer_scratch: alloc::boxed::Box<crate::dsp::sub_block_slicer::SortedMidiEvents>,
    pub velocity_matrix: crate::dsp::velocity_matrix::VelocityMatrix,
    pub vel_mod: crate::dsp::velocity_matrix::EvaluatedVelocityMod,
    pub legato: bool,
    pub active_note: Option<u8>,
    pub active_channel: Option<u8>,
    #[doc(hidden)]
    pub poly_voices: Box<[WavetablePolyVoice; MAX_WT_POLY_VOICES]>,
    #[doc(hidden)]
    pub voice_age_counter: u64,
    #[doc(hidden)]
    pub smoothed_poly_norm: f32,
    /// Configured baseline frequency parameter (`Hz`), restored by [`Self::reset_impl`].
    pub param_freq: f32,
    /// Configured baseline morph parameter (`[0.0, 1.0]`), restored by [`Self::reset_impl`].
    pub param_morph: f32,
    /// Configured baseline oversample parameter (`0.0` or `1.0`), restored by [`Self::reset_impl`].
    pub param_oversample: f32,
    pub pitch: f32,
    pub gain: f32,
    pub gain_smoother: crate::dsp::ParameterSmoother,
    pub morph_smoother: crate::dsp::ParameterSmoother,
    pub last_smoother_sr: f32,
    pub smoothers_initialized: bool,
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub tuning_table: Option<alloc::sync::Arc<crate::tuning::Tuning>>,
    pub freq_gate_env: f32,
    pub idle_freq_samples: u32,
    pub last_oversample_active: bool,
    pub oversample_initialized: bool,
    pub oversample_xfade_pos: u32,
    pub prev_raw_samples: [f32; MAX_XFADE_CHANNELS],
    pub last_reported_morph: f32,
    pub status_poll_divider: u8,
}

const DEFAULT_WAVETABLE_FREQ: f32 = 110.0;
pub(super) const WT_PARAM_SMOOTH_SECS: f32 = 0.004;
const OVERSAMPLE_XFADE_FRAMES: u32 = 48;
const MAX_XFADE_CHANNELS: usize = 16;
const STATUS_MORPH_EPSILON: f32 = 0.002;
const STATUS_ACTIVE_POLL_STRIDE: u8 = 6;
const ENV_IDLE_GAIN_EPSILON: f32 = 1.0e-7;

#[inline(always)]
#[must_use]
fn wrap_unit_phase_fast(next_p: f32) -> f32 {
    if (0.0..1.0).contains(&next_p) {
        next_p
    } else if (1.0..2.0).contains(&next_p) {
        next_p - 1.0
    } else if next_p.is_finite() {
        let w = next_p - next_p.fast_floor();
        if (0.0..1.0).contains(&w) { w } else { 0.0 }
    } else {
        0.0
    }
}

impl Default for WavetableNode {
    fn default() -> Self {
        let polar_cache_len = if cfg!(all(
            not(test),
            any(target_os = "none", feature = "embedded-dsp")
        )) {
            0
        } else {
            FFT_NUM_BINS
        };
        Self {
            phase: 0.0,
            freq: DEFAULT_WAVETABLE_FREQ,
            morph: DEFAULT_MORPH,
            oversample: 0.0,
            tables: Wavetables::default(),
            custom_table: None,
            custom_table_size: 2048.0,
            window: 1.0,
            output_downsamplers: vec![Downsampler::default(); 2],
            mono_in_buf: vec![0.0; INITIAL_MONO_IN_FRAMES],
            mono_out_buf: vec![0.0; INITIAL_MONO_OUT_FRAMES],
            multi_frame: None,
            fft_buf_a: vec![Complex::new(0.0, 0.0); polar_cache_len],
            fft_buf_b: vec![Complex::new(0.0, 0.0); polar_cache_len],
            cached_magnitudes: vec![0.0; polar_cache_len],
            cached_phases: vec![0.0; polar_cache_len],
            cached_spec_re: vec![0.0; polar_cache_len],
            cached_spec_im: vec![0.0; polar_cache_len],
            cached_lin_re: vec![0.0; polar_cache_len],
            cached_lin_im: vec![0.0; polar_cache_len],
            ifft_scratch: vec![Complex::new(0.0, 0.0); polar_cache_len],
            settled_wave_frame: vec![0.0; polar_cache_len],
            settled_max_harmonic: usize::MAX,
            settled_morph_pos: -1.0,
            settled_spectral_blend: -1.0,
            cached_morph_pos: -1.0,
            cached_frame_pair: (usize::MAX, usize::MAX),
            cached_custom_ptr: 0,
            cached_pair_max_harmonic: spectral::MAX_SPECTRAL_HARMONICS,
            cached_polar_valid: false,
            spectral_morph_amount: 0.0,
            spectral_morph: 0.0,
            unison: 1.0,
            spread: 0.0,
            detune: 0.0,
            voice_phases: [0.0, 0.13, 0.27, 0.41, 0.57, 0.71, 0.83, 0.94],
            env: crate::dsp::LiteEnvelope::default(),
            midi_controlled: 0.0,
            midi_note_driven: false,
            pending_midi: Box::new(heapless::Vec::new()),
            midi_slicer_scratch: alloc::boxed::Box::default(),
            velocity_matrix: crate::dsp::velocity_matrix::VelocityMatrix::default_synth(),
            vel_mod: crate::dsp::velocity_matrix::EvaluatedVelocityMod::default(),
            legato: false,
            active_note: None,
            active_channel: None,
            poly_voices: Box::new(core::array::from_fn(|_| WavetablePolyVoice::default())),
            voice_age_counter: 0,
            smoothed_poly_norm: 1.0,
            param_freq: DEFAULT_WAVETABLE_FREQ,
            param_morph: DEFAULT_MORPH,
            param_oversample: 0.0,
            pitch: 0.0,
            gain: 1.0,
            gain_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                1.0,
                WT_PARAM_SMOOTH_SECS,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            morph_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_MORPH,
                WT_PARAM_SMOOTH_SECS,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            last_smoother_sr: crate::constants::DEFAULT_SAMPLE_RATE,
            smoothers_initialized: false,
            attack: 0.01,
            decay: 0.1,
            sustain: 0.8,
            release: 0.2,
            tuning_table: None,
            freq_gate_env: GATE_CLOSED,
            idle_freq_samples: 0,
            last_oversample_active: false,
            oversample_initialized: false,
            oversample_xfade_pos: OVERSAMPLE_XFADE_FRAMES,
            prev_raw_samples: [0.0; MAX_XFADE_CHANNELS],
            last_reported_morph: -1.0,
            status_poll_divider: 0,
        }
    }
}

impl WavetableNode {
    pub fn activate_impl(&mut self, _sample_rate: f64, max_frames: usize) {
        let needed_in = max_frames
            .saturating_mul(OVERSAMPLE_FACTOR)
            .max(INITIAL_MONO_IN_FRAMES);
        let needed_out = max_frames.max(INITIAL_MONO_OUT_FRAMES);
        if self.mono_in_buf.len() < needed_in {
            self.mono_in_buf.resize(needed_in, 0.0);
        }
        if self.mono_out_buf.len() < needed_out {
            self.mono_out_buf.resize(needed_out, 0.0);
        }
        let max_downsamplers = if EMBEDDED_BUILD { 2 } else { 8 };
        if self.output_downsamplers.len() < max_downsamplers {
            self.output_downsamplers
                .resize_with(max_downsamplers, Downsampler::default);
        }
    }

    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        let changed = (self.morph - self.last_reported_morph).abs() >= STATUS_MORPH_EPSILON;
        if !changed {
            return None;
        }
        if self.last_reported_morph >= 0.0 && self.active_voices_impl() > 0 {
            self.status_poll_divider = self.status_poll_divider.wrapping_add(1);
            if self.status_poll_divider < STATUS_ACTIVE_POLL_STRIDE {
                return None;
            }
            self.status_poll_divider = 0;
        }
        self.last_reported_morph = self.morph;
        Some(crate::status::StatusUpdate::WavetablePosition(
            crate::graph::NodeId(uuid::Uuid::nil()),
            self.morph,
        ))
    }

    #[must_use]
    pub fn active_voices_impl(&self) -> u32 {
        let primary = u32::from(
            self.active_note.is_some() || self.env.state != crate::dsp::EnvelopeState::Idle,
        );
        primary + self.active_poly_count() as u32
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub fn handle_midi_event_impl(&mut self, event: crate::events::TimedMidiEvent) {
        if let Err(err) = self.pending_midi.push(event) {
            crate::logging::warn!("Wavetable: pending_midi full, dropping event: {err:?}");
        }
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        use crate::buffer_pool::Poolable;
        match message {
            crate::graph::GraphMessage::MidiEvent(events) => {
                self.extend_pending_midi(&events);
                crate::events::TimedMidiEvent::return_to_global(events);
            }
            crate::graph::GraphMessage::HardStop
            | crate::graph::GraphMessage::KillLowestPriorityVoice => {
                self.pending_midi.clear();
                self.silence_voice_immediately();
            }
            crate::graph::GraphMessage::TriggerNote { note, velocity } => {
                self.handle_midi_event_impl(crate::events::TimedMidiEvent {
                    timing: 0,
                    event: crate::events::MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity,
                    },
                });
            }
            crate::graph::GraphMessage::ReleaseNote { note } => {
                const DEFAULT_MIDI_CHANNEL: u8 = 0;
                let release_ch = match self.active_channel {
                    Some(ch) => ch,
                    None => DEFAULT_MIDI_CHANNEL,
                };
                self.handle_midi_event_impl(crate::events::TimedMidiEvent {
                    timing: 0,
                    event: crate::events::MidiEvent::NoteOff {
                        channel: release_ch,
                        note,
                        velocity: 0.0,
                    },
                });
            }
            crate::graph::GraphMessage::LoadScl { data } => {
                super::tuning_helpers::apply_load_scl(&mut self.tuning_table, &data);
            }
            crate::graph::GraphMessage::LoadKbm { data } => {
                super::tuning_helpers::apply_load_kbm(&mut self.tuning_table, &data);
            }
            crate::graph::GraphMessage::LoadSample { data, .. } => {
                // Zero-allocation / zero-FFT RT swap: multi-frame FFT preparation must be done
                // off-RT via `prepare_wavetable_off_rt` + `GraphMessage::Custom(PreparedWavetable)`.
                self.multi_frame = None;
                self.custom_table = Some(data);
                self.cached_morph_pos = -1.0;
                self.cached_frame_pair = (usize::MAX, usize::MAX);
                self.settled_max_harmonic = usize::MAX;
            }
            crate::graph::GraphMessage::Custom(custom) => {
                if let Some(prepared) = custom.as_any().downcast_ref::<PreparedWavetable>() {
                    self.multi_frame.clone_from(&prepared.multi_frame);
                    self.custom_table = Some(alloc::sync::Arc::clone(&prepared.flat_table));
                    self.cached_morph_pos = -1.0;
                    self.cached_frame_pair = (usize::MAX, usize::MAX);
                    self.settled_max_harmonic = usize::MAX;
                } else if let Some(state) = custom.as_any().downcast_ref::<WavetableState>() {
                    self.apply_wavetable_state(state);
                }
            }
            message => {
                crate::logging::error!("[WavetableNode] Unexpected message: {message:?}");
            }
        }
    }

    const fn apply_wavetable_state(&mut self, state: &WavetableState) {
        self.freq = state.frequency;
        self.param_freq = state.frequency;
        self.pitch = state.pitch;
        self.morph = state.morph;
        self.param_morph = state.morph;
        self.oversample = if state.oversample { 1.0 } else { 0.0 };
        self.param_oversample = self.oversample;
        self.spectral_morph_amount = state.spectral_morph.clamp(0.0, 1.0);
        self.spectral_morph = self.spectral_morph_amount;
        self.unison = state.unison as f32;
        self.spread = state.spread;
        self.detune = state.detune;
        self.midi_controlled = if state.midi_controlled { 1.0 } else { 0.0 };
        self.legato = state.legato;
        self.velocity_matrix.vel_curve = state.vel_curve;
        self.velocity_matrix.vel_to_amp = state.vel_to_amp;
        self.velocity_matrix.vel_to_cutoff_st = state.vel_to_cutoff_st;
        self.velocity_matrix.vel_to_filter_env = state.vel_to_filter_env;
        self.velocity_matrix.vel_to_attack = state.vel_to_attack;
        self.velocity_matrix.vel_to_sample_offset = state.vel_to_sample_offset;
        self.velocity_matrix.release_vel_to_release = state.release_vel_to_release;
        self.window = state.window as f32;
        self.custom_table_size = state.custom_table_size;
        self.gain = state.gain;
        self.attack = state.attack;
        self.decay = state.decay;
        self.sustain = state.sustain;
        self.release = state.release;
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        if self.oversample > HALF_SCALE {
            OversampleMode::MinimumPhaseIir.latency_samples(OVERSAMPLE_FACTOR)
                / (OVERSAMPLE_FACTOR as u32)
        } else {
            0
        }
    }

    #[inline]
    #[must_use]
    fn advance_freq_gate(&mut self, freq_hz: f32, gate_step: f32) -> f32 {
        if freq_hz.abs() > MIN_ACTIVE_FREQ_HZ {
            self.idle_freq_samples = 0;
            if self.freq_gate_env >= GATE_OPEN {
                return GATE_OPEN;
            }
            self.freq_gate_env = (self.freq_gate_env + gate_step).min(GATE_OPEN);
        } else {
            self.idle_freq_samples = self.idle_freq_samples.saturating_add(1);
            if self.freq_gate_env <= GATE_CLOSED {
                return GATE_CLOSED;
            }
            if self.idle_freq_samples < ZERO_FREQ_HOLD_SAMPLES {
                if self.freq_gate_env >= GATE_OPEN {
                    return GATE_OPEN;
                }
            } else {
                self.freq_gate_env = (self.freq_gate_env - gate_step).max(GATE_CLOSED);
            }
        }
        HALF_SCALE
            * (GATE_OPEN
                - crate::fast_math::cos_exact_f32(core::f32::consts::PI * self.freq_gate_env))
    }

    pub fn reset_impl(&mut self) {
        self.phase = 0.0;
        self.freq = self.param_freq;
        self.morph = self.param_morph;
        self.oversample = self.param_oversample;
        self.voice_phases = [0.0, 0.13, 0.27, 0.41, 0.57, 0.71, 0.83, 0.94];
        self.env.state = crate::dsp::EnvelopeState::Idle;
        self.env.current_level = 0.0;
        self.env.fade_start_level = 0.0;
        self.env.fade_phase = 0.0;
        self.env.is_fade_out = false;
        self.midi_note_driven = false;
        self.vel_mod = crate::dsp::velocity_matrix::EvaluatedVelocityMod::default();
        self.pending_midi.clear();
        self.midi_slicer_scratch.clear();
        self.active_note = None;
        self.active_channel = None;
        self.poly_voices.fill_with(WavetablePolyVoice::default);
        self.voice_age_counter = 0;
        self.smoothed_poly_norm = 1.0;
        self.freq_gate_env = GATE_CLOSED;
        self.idle_freq_samples = 0;
        self.cached_morph_pos = -1.0;
        self.cached_frame_pair = (usize::MAX, usize::MAX);
        self.cached_custom_ptr = 0;
        self.cached_pair_max_harmonic = spectral::MAX_SPECTRAL_HARMONICS;
        self.cached_polar_valid = false;
        self.settled_max_harmonic = usize::MAX;
        self.settled_morph_pos = -1.0;
        self.settled_spectral_blend = -1.0;
        self.gain_smoother.set_immediate(self.gain);
        self.morph_smoother.set_immediate(self.param_morph);
        self.smoothers_initialized = false;
        self.last_oversample_active = false;
        self.oversample_initialized = false;
        self.oversample_xfade_pos = OVERSAMPLE_XFADE_FRAMES;
        self.prev_raw_samples = [0.0; MAX_XFADE_CHANNELS];
        self.last_reported_morph = -1.0;
        self.status_poll_divider = 0;
        for ds in &mut self.output_downsamplers {
            ds.reset();
        }
    }

    #[must_use]
    pub fn extra_parameters_impl(&self) -> Vec<crate::graph::ParameterDefinition> {
        use crate::graph::ParameterDefinition;
        vec![
            ParameterDefinition::new("attack", "Attack", 0.0005, 10.0, 0.01).with_unit("s"),
            ParameterDefinition::new("decay", "Decay", 0.001, 20.0, 0.1).with_unit("s"),
            ParameterDefinition::new("sustain", "Sustain", 0.0, 1.0, 0.8),
            ParameterDefinition::new("release", "Release", 0.001, 20.0, 0.2).with_unit("s"),
            ParameterDefinition::new("pitch", "Pitch Offset", -24.0, 24.0, 0.0).with_unit("st"),
            ParameterDefinition::new("gain", "Gain", 0.0, 16.0, 1.0),
        ]
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        let Some(v) = value.as_control().filter(|x| x.is_finite()) else {
            return;
        };
        match name {
            "freq" | "frequency" => {
                self.freq = v.clamp(0.0, 20000.0);
                self.param_freq = self.freq;
            }
            "pitch" | "pitch_offset" => self.pitch = v.clamp(-24.0, 24.0),
            "morph" | "position" | "wavetable_pos" | "wavetable_morph" => {
                self.morph = v.clamp(0.0, 1.0);
                self.param_morph = self.morph;
                self.morph_smoother.set_target(self.morph.clamp(0.0, 0.999));
            }
            "oversample" => {
                self.oversample = v.clamp(0.0, 1.0);
                self.param_oversample = self.oversample;
            }
            "spectral_morph" | "spectral" => {
                self.spectral_morph = v.clamp(0.0, 1.0);
                self.spectral_morph_amount = self.spectral_morph;
            }
            "unison" | "voices" => self.unison = v.clamp(1.0, 8.0),
            "spread" | "wavetable_spread" => self.spread = v.clamp(0.0, 1.0),
            "detune" => self.detune = v.clamp(0.0, 1.0),
            "midi_controlled" => self.midi_controlled = v.clamp(0.0, 1.0),
            "gain" | "vol" | "volume" | "level" => {
                self.gain = v.clamp(0.0, 16.0);
                self.gain_smoother.set_target(self.gain);
            }
            "attack" => self.attack = v.clamp(0.0005, 10.0),
            "decay" => self.decay = v.clamp(0.001, 20.0),
            "sustain" => self.sustain = v.clamp(0.0, 1.0),
            "release" => self.release = v.clamp(0.001, 20.0),
            "legato" => self.legato = v >= 0.5,
            "vel_curve" => self.velocity_matrix.vel_curve = v.clamp(-1.0, 1.0),
            "vel_to_amp" => self.velocity_matrix.vel_to_amp = v.clamp(0.0, 1.0),
            "vel_to_cutoff" | "vel_to_cutoff_st" => {
                self.velocity_matrix.vel_to_cutoff_st = v.clamp(-60.0, 60.0);
            }
            "vel_to_filter_env" => self.velocity_matrix.vel_to_filter_env = v.clamp(-1.0, 1.0),
            "vel_to_attack" => self.velocity_matrix.vel_to_attack = v.clamp(-1.0, 1.0),
            "vel_to_sample_offset" => {
                self.velocity_matrix.vel_to_sample_offset = v.clamp(0.0, 0.5);
            }
            "release_vel_to_release" => {
                self.velocity_matrix.release_vel_to_release = v.clamp(-1.0, 1.0);
            }
            "window" => self.window = v.clamp(0.0, 3.0),
            "custom_table_size" => self.custom_table_size = v.clamp(256.0, 8192.0),
            _ => {}
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        let v = match name {
            "freq" | "frequency" => self.freq,
            "pitch" | "pitch_offset" => self.pitch,
            "morph" | "position" | "wavetable_pos" | "wavetable_morph" => self.morph,
            "oversample" => self.oversample,
            "spectral_morph" | "spectral" => self.spectral_morph_amount,
            "unison" | "voices" => self.unison,
            "spread" | "wavetable_spread" => self.spread,
            "detune" => self.detune,
            "midi_controlled" => self.midi_controlled,
            "gain" | "vol" | "volume" | "level" => self.gain,
            "attack" => self.attack,
            "decay" => self.decay,
            "sustain" => self.sustain,
            "release" => self.release,
            "legato" => {
                if self.legato {
                    1.0
                } else {
                    0.0
                }
            }
            "vel_curve" => self.velocity_matrix.vel_curve,
            "vel_to_amp" => self.velocity_matrix.vel_to_amp,
            "vel_to_cutoff" | "vel_to_cutoff_st" => self.velocity_matrix.vel_to_cutoff_st,
            "vel_to_filter_env" => self.velocity_matrix.vel_to_filter_env,
            "vel_to_attack" => self.velocity_matrix.vel_to_attack,
            "vel_to_sample_offset" => self.velocity_matrix.vel_to_sample_offset,
            "release_vel_to_release" => self.velocity_matrix.release_vel_to_release,
            "window" => self.window,
            "custom_table_size" => self.custom_table_size,
            _ => return None,
        };
        Some(crate::graph::DataValue::Control(v))
    }

    fn downsample_output_buffer(
        &mut self,
        out_buf: crate::graph::AudioBuffer,
        outputs: &mut WavetableNodeOutputsWriter,
        frames: usize,
        proc_frames: usize,
        channels: usize,
        pool: &mut AudioBufferPool,
    ) {
        if self.output_downsamplers.len() < channels {
            self.output_downsamplers
                .resize_with(channels, Downsampler::default);
        }
        let mut down = pool.get_audio_buffer(frames, channels);
        let work_raw = out_buf.as_raw();
        let down_raw = down.as_raw_mut();

        let mut handled_stereo = false;
        if channels == 2
            && let [down_l, down_r, ..] = &mut self.output_downsamplers[..]
        {
            handled_stereo = Downsampler::try_process_stereo_interleaved(
                down_l, down_r, work_raw, down_raw, frames,
            );
        }
        if !handled_stereo {
            if self.mono_in_buf.len() < proc_frames {
                self.mono_in_buf.resize(proc_frames, 0.0);
            }
            if self.mono_out_buf.len() < frames {
                self.mono_out_buf.resize(frames, 0.0);
            }
            let mono_in = &mut self.mono_in_buf[..proc_frames];
            let mono_out = &mut self.mono_out_buf[..frames];
            for ch in 0..channels {
                for j in 0..proc_frames {
                    mono_in[j] = work_raw[j * channels + ch];
                }
                self.output_downsamplers[ch].process_block(mono_in, mono_out);
                for j in 0..frames {
                    down_raw[j * channels + ch] = mono_out[j];
                }
            }
        }

        self.blend_oversample_on_xfade(work_raw, down_raw, frames, channels);
        pool.return_audio_buffer(out_buf);
        outputs.set_out(down, pool);
    }

    fn sync_oversample_state(&mut self, oversample_bool: bool) {
        if !self.oversample_initialized {
            self.oversample_initialized = true;
            self.last_oversample_active = oversample_bool;
            self.oversample_xfade_pos = OVERSAMPLE_XFADE_FRAMES;
        } else if oversample_bool != self.last_oversample_active {
            self.last_oversample_active = oversample_bool;
            self.oversample_xfade_pos = 0;
            if oversample_bool {
                for ds in &mut self.output_downsamplers {
                    ds.reset();
                }
            }
        }
    }

    fn build_slice_config(
        &self,
        inputs: &WavetableNodeInputs<'_>,
        channels: usize,
        oversample_bool: bool,
        inv_sr: f32,
        nyquist: f32,
        (table_size, num_tables, can_settle_frame): (usize, usize, bool),
    ) -> WavetableSliceConfig {
        let unison_voices = (inputs.unison.base().fast_round() as usize).clamp(1, 8);
        let detune_amount = inputs.detune.base().clamp(0.0, 1.0);
        let spread_amount = if unison_voices > 1 {
            inputs.spread.base().clamp(0.0, 1.0)
        } else {
            0.0
        };
        let pitch_ratio = if self.pitch.abs() > f32::EPSILON {
            crate::fast_math::semitone_ratio(self.pitch)
        } else {
            1.0
        };
        let (unison_ratios, unison_gains, max_unison_ratio, norm_scale) =
            poly::compute_wt_unison_tables(unison_voices, detune_amount, spread_amount);
        let use_spectral = self.spectral_morph > MORPH_CACHE_THRESHOLD;
        let effective_blend = if use_spectral {
            self.spectral_morph_amount
        } else {
            0.0
        };
        WavetableSliceConfig {
            channels,
            oversample_bool,
            inv_sr,
            nyquist,
            table_size,
            num_tables,
            use_spectral,
            allow_settled_frame: false,
            settled_blend: can_settle_frame.then_some(effective_blend),
            max_unison_ratio,
            unison_voices,
            unison_ratios,
            unison_gains,
            norm_scale,
            pitch_ratio,
        }
    }

    #[inline(never)]
    fn render_midi_sliced_segments(
        &mut self,
        inputs: &WavetableNodeInputs<'_>,
        frames: usize,
        slice_cfg: &mut WavetableSliceConfig,
        out_raw: &mut [f32],
    ) {
        let midi_in = inputs.midi.as_ref().map_or(&[][..], |b| b.as_vec());
        let factor = if slice_cfg.oversample_bool {
            OVERSAMPLE_FACTOR
        } else {
            1
        };
        let proc_sr = slice_cfg.nyquist * 2.0;
        self.midi_slicer_scratch
            .populate_from_two_slices(&self.pending_midi, midi_in, frames);
        self.pending_midi.clear();
        let mut cur_frame = 0usize;
        let mut ev_cursor = 0usize;
        while let Some(range) =
            self.midi_slicer_scratch
                .next_slice_range(frames, &mut cur_frame, &mut ev_cursor)
        {
            let mut ev_idx = range.event_start;
            while ev_idx < range.event_end {
                let ev = self.midi_slicer_scratch.as_slice()[ev_idx];
                self.handle_midi_slice_events(core::slice::from_ref(&ev), proc_sr);
                ev_idx += 1;
            }
            self.update_settled_frame_flag(
                slice_cfg,
                &inputs.freq,
                range.start_frame..range.end_frame,
            );
            self.render_wavetable_slice(
                (range.start_frame * factor)..(range.end_frame * factor),
                &inputs.freq,
                &inputs.morph,
                slice_cfg,
                out_raw,
            );
        }
    }

    fn sync_block_input_fields(
        &mut self,
        inputs: &WavetableNodeInputs<'_>,
        frames: usize,
    ) -> (bool, bool, bool, usize) {
        self.midi_controlled = inputs.midi_controlled.base();
        let freq_is_settled = inputs.freq.is_constant();
        if freq_is_settled && self.midi_controlled <= HALF_SCALE && !self.midi_note_driven {
            self.freq = inputs.freq.base();
        }
        let morph_is_settled = inputs.morph.is_constant();
        if morph_is_settled {
            self.morph = inputs.morph.base();
        } else if frames > 0 {
            self.morph = inputs.morph.at(frames.saturating_sub(1)).clamp(0.0, 1.0);
        }
        let oversample_bool = inputs.oversample.base() > HALF_SCALE;
        self.oversample = if oversample_bool { 1.0 } else { 0.0 };
        self.sync_oversample_state(oversample_bool);
        if let Some(ct) = inputs.custom_table {
            self.custom_table = Some(ct.clone());
        }
        let custom_table_size_usize = inputs.custom_table_size.base() as usize;
        self.spectral_morph = inputs.spectral_morph.base().clamp(0.0, 1.0);
        self.spectral_morph_amount = self.spectral_morph;
        if inputs.window.is_constant() {
            self.window = inputs.window.base().clamp(0.0, 3.0);
        }
        (
            freq_is_settled,
            morph_is_settled,
            oversample_bool,
            custom_table_size_usize,
        )
    }

    pub(crate) fn process(
        &mut self,
        inputs: WavetableNodeInputs,
        outputs: &mut WavetableNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let (freq_is_settled, morph_is_settled, oversample_bool, custom_table_size_usize) =
            self.sync_block_input_fields(&inputs, frames);

        let channels = context.channels;
        let has_midi = !self.pending_midi.is_empty()
            || inputs.midi.as_ref().is_some_and(|b| !b.as_vec().is_empty());
        let midi_gated = self.midi_controlled > HALF_SCALE || self.midi_note_driven;
        let idle_midi_voice = midi_gated
            && self.active_note.is_none()
            && self.env.is_idle()
            && self.active_poly_count() == 0;
        let idle_continuous_voice = !midi_gated
            && freq_is_settled
            && self.freq.abs() <= MIN_ACTIVE_FREQ_HZ
            && self.freq_gate_env <= GATE_CLOSED;
        let gain_settled_silent = self.gain <= ENV_IDLE_GAIN_EPSILON
            && (!self.smoothers_initialized || self.gain_smoother.current <= ENV_IDLE_GAIN_EPSILON);
        if !has_midi
            && self.oversample_xfade_pos >= OVERSAMPLE_XFADE_FRAMES
            && (idle_midi_voice || idle_continuous_voice || gain_settled_silent)
        {
            self.gain_smoother.set_immediate(self.gain);
            self.morph_smoother
                .set_immediate(self.morph.clamp(0.0, 0.999));
            if let Some(m) = inputs.midi {
                pool.return_midi_buffer(m);
            }
            let silent_out = pool.get_audio_buffer_zeroed(frames, channels);
            outputs.set_out(silent_out, pool);
            return;
        }

        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);
        let factor = if oversample_bool {
            OVERSAMPLE_FACTOR
        } else {
            1
        };
        let proc_frames = frames * factor;
        let proc_sr = sample_rate * (factor as f32);
        let inv_sr = 1.0 / proc_sr;
        let nyquist = proc_sr * HALF_SCALE;
        let was_silent = if midi_gated {
            idle_midi_voice
        } else {
            self.freq_gate_env <= GATE_CLOSED
        };
        self.sync_wavetable_smoothers(proc_sr, morph_is_settled, was_silent);

        let (table_size, num_tables) = self.resolve_table_dims_and_init_cache(
            custom_table_size_usize,
            morph_is_settled,
            &inputs.morph,
        );

        let can_settle_frame =
            table_size == TABLE_SIZE && spectral::is_param_slow_in_block(&inputs.morph, frames);
        let mut slice_cfg = self.build_slice_config(
            &inputs,
            channels,
            oversample_bool,
            inv_sr,
            nyquist,
            (table_size, num_tables, can_settle_frame),
        );

        let mut out_buf = pool.get_audio_buffer(proc_frames, channels);
        let out_raw = out_buf.as_raw_mut();
        if has_midi {
            self.render_midi_sliced_segments(&inputs, frames, &mut slice_cfg, out_raw);
        } else {
            self.update_settled_frame_flag(&mut slice_cfg, &inputs.freq, 0..frames);
            self.render_wavetable_slice(
                0..proc_frames,
                &inputs.freq,
                &inputs.morph,
                &slice_cfg,
                out_raw,
            );
        }
        if let Some(m) = inputs.midi {
            pool.return_midi_buffer(m);
        }

        if oversample_bool {
            self.downsample_output_buffer(out_buf, outputs, frames, proc_frames, channels, pool);
        } else {
            self.blend_oversample_off_xfade(out_buf.as_raw_mut(), frames, channels);
            outputs.set_out(out_buf, pool);
        }
    }

    #[inline(never)]
    fn render_wavetable_slice(
        &mut self,
        proc_range: core::ops::Range<usize>,
        freq_param: &crate::graph::param::Param<'_>,
        morph_param: &crate::graph::param::Param<'_>,
        cfg: &WavetableSliceConfig,
        out_raw: &mut [f32],
    ) {
        let channels = cfg.channels;
        if !self.phase.is_finite() {
            self.phase = 0.0;
        }
        let midi_gated = self.midi_controlled > HALF_SCALE || self.midi_note_driven;
        let gate_step = (cfg.inv_sr / FREQ_GATE_RAMP_SECS).min(GATE_OPEN);
        let freq_const = freq_param.is_constant();
        let morph_const = morph_param.is_constant();
        let pre_slice_smoothers = (self.gain_smoother.clone(), self.morph_smoother.clone());

        let slice_range = proc_range.clone();
        for i in proc_range {
            let mod_idx = if cfg.oversample_bool {
                i / OVERSAMPLE_FACTOR
            } else {
                i
            };
            let mut f = self.freq * cfg.pitch_ratio;
            if !freq_const {
                f += freq_param.at(mod_idx);
            }
            let cur_gain = self.gain_smoother.process();
            let m = if morph_const {
                self.morph_smoother.process().clamp(0.0, 0.999)
            } else {
                let raw_m = morph_param.at(mod_idx).clamp(0.0, 0.999);
                self.morph_smoother.set_immediate(raw_m);
                raw_m
            };
            let env_gain = if midi_gated {
                self.env.process() * self.vel_mod.amp_gain * cur_gain
            } else {
                cur_gain * self.advance_freq_gate(f, gate_step)
            };
            if env_gain.abs() <= ENV_IDLE_GAIN_EPSILON {
                let inc = (f * cfg.inv_sr).clamp(-1.0, 1.0);
                self.phase = wrap_unit_phase_fast(self.phase + inc);
                for ch in 0..channels {
                    out_raw[i * channels + ch] = 0.0;
                }
                continue;
            }

            self.maybe_refresh_morph_in_slice(m, f, cfg);

            let inc = (f * cfg.inv_sr).clamp(-1.0, 1.0);
            self.phase = wrap_unit_phase_fast(self.phase + inc);
            self.write_primary_wave_frame(
                f,
                m,
                env_gain,
                cfg,
                &mut out_raw[i * channels..(i + 1) * channels],
            );
        }
        if midi_gated {
            self.mix_poly_wavetable_slice(
                slice_range,
                pre_slice_smoothers,
                freq_param,
                morph_param,
                cfg,
                out_raw,
            );
        }
    }
}

pub(super) struct WavetableSliceConfig {
    channels: usize,
    oversample_bool: bool,
    inv_sr: f32,
    nyquist: f32,
    table_size: usize,
    num_tables: usize,
    use_spectral: bool,
    allow_settled_frame: bool,
    settled_blend: Option<f32>,
    max_unison_ratio: f32,
    unison_voices: usize,
    unison_ratios: [f32; 8],
    unison_gains: [(f32, f32); 8],
    norm_scale: f32,
    pitch_ratio: f32,
}

#[cfg(test)]
mod tests;
