//! Polyphonic modal physical-modeling synthesizer via banks of parallel 2nd-order `f64` resonators.
//!
//! Each voice renders up to 24 modes characterised by a frequency ratio, amplitude, and
//! exponential decay, driven by a sample-rate-invariant Hertzian mallet strike pulse plus
//! contact noise (or external audio input). Material presets model metal, wood, glass, membrane,
//! arch-undercut concert marimba & vibraphone bars, 5-point-tuned cast bronze bells, and
//! air-loaded parabolic copper-bowl orchestral timpani.

use alloc::{boxed::Box, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    dsp::{
        ParameterSmoother,
        sub_block_slicer::{MIDI_CC_ALL_NOTES_OFF, MIDI_CC_ALL_SOUND_OFF},
    },
    events::MidiEvent,
    fast_math::FastMathExt,
    graph::{AudioBufferPool, ProcessContext},
};

mod poly;
#[cfg(test)]
mod tests;

use poly::{
    MAX_MATERIAL_VALUE, MAX_POLY_MODAL_VOICES, MODAL_SILENCE_EPS, ModalPolyVoice,
    advance_mallet_strike, alloc_modal_poly_voices, bronze_bell_tables, build_mode_coeffs,
    mallet_profile, marimba_bar_tables, select_modal_poly_slot, timpani_head_tables,
    tona_bar_tables,
};

/// Maximum number of modal resonators per voice channel.
const MAX_MODES: usize = 24;
/// Default number of active modes.
const DEFAULT_NUM_MODES: usize = 20;
/// Pre-allocated channel capacity on construction for zero-RT-alloc cold starts.
#[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
const PREALLOC_CHANNELS: usize = 2;
/// Pre-allocated channel capacity on construction for zero-RT-alloc cold starts.
#[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
const PREALLOC_CHANNELS: usize = 16;
/// Deterministic PRNG seed used on construction and `reset_impl`.
const DEFAULT_RAND_SEED: u32 = 54321;

const DEFAULT_GAIN: f32 = 1.0;
const DEFAULT_MIX: f32 = 1.0;
const DEFAULT_DAMPING: f32 = 0.5;
const DEFAULT_BRIGHTNESS: f32 = 0.7;
const DEFAULT_LAST_VELOCITY: f32 = 1.0;
const MIN_STRIKE_VELOCITY: f32 = 0.05;

pub(super) const REFERENCE_SAMPLE_RATE: f64 = 44_100.0;
pub(super) const MODAL_EXCITATION_REFERENCE_DECAY_S: f64 = 4.0;
pub(super) const MODAL_NYQUIST_GUARD_RATIO: f32 = 0.49;
pub(super) const DAMPING_DECAY_SCALE_S: f32 = 10.0;
pub(super) const MIN_MODE_DECAY_S: f32 = 0.001;

pub(super) const EXCITATION_DURATION_S: f32 = 0.003;
pub(super) const MIN_EXCITATION_SAMPLES: f32 = 16.0;
pub(super) const MALLET_CONTACT_DURATION_S: f32 = 0.000_16;
pub(super) const MALLET_PULSE_GAIN: f32 = 1.45;
pub(super) const STRIKE_COMMON_NOISE_GAIN: f32 = 0.12;
pub(super) const STRIKE_SIDE_NOISE_GAIN: f32 = 0.14;
pub(super) const STRIKE_VELOCITY_SCALE: f32 = 1.5;
const SMOOTH_TAU_S: f32 = 0.0009;
const MODAL_PARAM_SMOOTH_SECS: f32 = 0.005;
const MODAL_SMOOTH_SUBBLOCK_FRAMES: usize = 32;
pub(super) const BIPOLAR_NOISE_SCALE: f32 = 2.0 / ((1_u32 << 24) as f32);
const PRIMARY_HOLD_SAMPLES: usize = 512;
const PRIMARY_STEAL_XFADE_S: f32 = 0.0025;
const MIN_PRIMARY_STEAL_SAMPLES: u32 = 16;
const MAX_PRIMARY_STEAL_SAMPLES: u32 = 512;

/// Predefined physical mode-ratio, amplitude, and decay profiles for acoustic resonators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, audio_engine_macros::ParamEnum)]
#[repr(u8)]
pub enum Material {
    /// Metallic timbre — near-harmonic with slight bar stiffness inharmonicity.
    #[default]
    #[param_enum(tag = "metal", aliases = ["steel", "iron", "bell"])]
    Metal = 0,
    /// Uniform wooden bar timbre — Euler-Bernoulli transverse modes with rapid HF decay.
    #[param_enum(tag = "wood", aliases = ["rosewood", "marimba"])]
    Wood = 1,
    /// Crystalline glass timbre — widely spaced luminous upper modes.
    #[param_enum(tag = "glass", aliases = ["crystal", "celesta"])]
    Glass = 2,
    /// Circular drum membrane — Bessel-function radial/azimuthal zero ratios.
    #[param_enum(tag = "membrane", aliases = ["drum", "ceramic", "clay"])]
    Membrane = 3,
    /// Concert arch-undercut Honduras rosewood marimba bar (`1 : 4 : 9.88`) + tube resonator.
    #[param_enum(tag = "marimba_bar", aliases = ["arch_wood", "concert_marimba"])]
    MarimbaBar = 4,
    /// Concert arch-undercut aluminum vibraphone bar (`1 : 4 : 10.02`) with `NoteOff` felt damper.
    #[param_enum(tag = "tona_bar", aliases = ["vibraphone", "aluminum"])]
    TonaBar = 5,
    /// 5-point-tuned cast bronze church/orchestral bell (`0.5 : 1 : 1.189 : 1.5 : 2 : 3 : 4`).
    #[param_enum(tag = "bronze", aliases = ["carillon", "church_bell", "tubular"])]
    BronzeBell = 6,
    /// Air-loaded parabolic copper-bowl concert timpani (`1 : 1.50 : 2.00 : 2.44 : 2.89`).
    #[param_enum(tag = "timpani", aliases = ["kettledrum", "kettle"])]
    TimpaniHead = 7,
}

impl Material {
    /// Returns the frequency-ratio table for this material (up to `MAX_MODES`).
    #[must_use]
    pub fn mode_ratios(self) -> [f32; MAX_MODES] {
        match self {
            Self::Metal => Self::metal_ratios(),
            Self::Wood => Self::wood_ratios(),
            Self::Glass => Self::glass_ratios(),
            Self::Membrane => Self::membrane_ratios(),
            Self::MarimbaBar => marimba_bar_tables().0,
            Self::TonaBar => tona_bar_tables().0,
            Self::BronzeBell => bronze_bell_tables().0,
            Self::TimpaniHead => timpani_head_tables().0,
        }
    }

    /// Returns per-mode amplitude weights for this material.
    #[must_use]
    pub fn mode_amplitudes(self) -> [f32; MAX_MODES] {
        match self {
            Self::MarimbaBar => return marimba_bar_tables().1,
            Self::TonaBar => return tona_bar_tables().1,
            Self::BronzeBell => return bronze_bell_tables().1,
            Self::TimpaniHead => return timpani_head_tables().1,
            Self::Metal | Self::Wood | Self::Glass | Self::Membrane => {}
        }
        let mut amps = [0.0; MAX_MODES];
        for (i, amp) in amps.iter_mut().enumerate() {
            let idx = (i + 1) as f32;
            *amp = match self {
                Self::Metal => 1.0 / idx,
                Self::Wood => 1.0 / (idx * idx),
                Self::Glass => 1.0 / idx.fast_powf(0.7),
                _ => 1.0 / idx.fast_powf(1.2),
            };
        }
        amps
    }

    /// Returns per-mode decay multipliers for this material.
    #[must_use]
    pub fn mode_decays(self) -> [f32; MAX_MODES] {
        match self {
            Self::MarimbaBar => return marimba_bar_tables().2,
            Self::TonaBar => return tona_bar_tables().2,
            Self::BronzeBell => return bronze_bell_tables().2,
            Self::TimpaniHead => return timpani_head_tables().2,
            Self::Metal | Self::Wood | Self::Glass | Self::Membrane => {}
        }
        let mut d = [1.0; MAX_MODES];
        for (i, val) in d.iter_mut().enumerate() {
            let idx = (i + 1) as f32;
            *val = match self {
                Self::Metal => 1.0 / (1.0 + idx * 0.05),
                Self::Wood => 1.0 / (1.0 + idx * 0.3),
                Self::Glass => 1.0 / (1.0 + idx * 0.1),
                _ => 1.0 / (1.0 + idx * 0.15),
            };
        }
        d
    }

    fn metal_ratios() -> [f32; MAX_MODES] {
        let mut r = [0.0; MAX_MODES];
        for (i, val) in r.iter_mut().enumerate() {
            let n = (i + 1) as f32;
            *val = n * (1.0 + 0.0004 * n * n);
        }
        r
    }

    const fn wood_ratios() -> [f32; MAX_MODES] {
        [
            1.0, 2.76, 5.40, 8.93, 13.34, 18.64, 24.82, 31.87, 39.81, 48.63, 58.33, 68.91, 80.37,
            92.71, 105.93, 120.03, 134.99, 150.84, 167.56, 185.16, 203.63, 222.98, 243.20, 264.30,
        ]
    }

    fn glass_ratios() -> [f32; MAX_MODES] {
        let mut r = [0.0; MAX_MODES];
        for (i, val) in r.iter_mut().enumerate() {
            let n = (i + 1) as f32;
            *val = n * (n + 1.0) * 0.5;
        }
        r
    }

    const fn membrane_ratios() -> [f32; MAX_MODES] {
        [
            1.000, 1.594, 2.136, 2.296, 2.653, 2.918, 3.156, 3.501, 3.600, 3.652, 4.060, 4.154,
            4.347, 4.610, 4.832, 5.130, 5.267, 5.404, 5.579, 5.815, 6.015, 6.153, 6.382, 6.572,
        ]
    }
}

impl From<f32> for Material {
    fn from(v: f32) -> Self {
        Self::from_param(v)
    }
}

/// State of a single modal resonator (2nd-order `f64` IIR).
#[derive(Debug, Clone, Copy)]
pub struct ModalMode {
    y1: f64,
    y2: f64,
    pub ratio: f32,
    pub amplitude: f32,
    pub decay_mult: f32,
}

impl Default for ModalMode {
    fn default() -> Self {
        Self {
            y1: 0.0,
            y2: 0.0,
            ratio: 1.0,
            amplitude: 1.0,
            decay_mult: 1.0,
        }
    }
}

#[derive(Debug, Clone)]
struct ChannelModes {
    modes: [ModalMode; MAX_MODES],
}

impl Default for ChannelModes {
    fn default() -> Self {
        Self {
            modes: [ModalMode::default(); MAX_MODES],
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct ModeCoefficients {
    pub drive: f64,
    pub c1: f64,
    pub c2: f64,
}

/// 8-voice polyphonic physical-modeling modal resonator synthesizer.
#[derive(Debug)]
#[audio_node]
#[node(name = "ModalSynth", doc = "docs/modules/modal_synth.md", source)]
#[inputs(
    r#in(Audio, doc = "Excitation Input"),
    midi(Midi, doc = "MIDI Input"),
    freq(Control, Audio, default = 440.0, min = 20.0, max = 10000.0, unit = "Hz", doc = "Fundamental Frequency"),
    damping(Control, default = 0.5, min = 0.0, max = 1.0, doc = "Global Decay Multiplier"),
    brightness(Control, default = 0.7, min = 0.0, max = 1.0, doc = "Higher-Mode Attenuation"),
    material(Control, enum_type = Material, default = 0.0, doc = "Material Preset (0=Metal 1=Wood 2=Glass 3=Membrane 4=MarimbaBar 5=TonaBar 6=BronzeBell 7=TimpaniHead)"),
    mix(Control, default = 1.0, min = 0.0, max = 1.0, doc = "Dry/Wet Mix")
)]
#[outputs(out(Audio, required, doc = "Mono/Stereo Output"))]
pub struct ModalSynthNode {
    pub gain: f32,
    pub freq: f32,
    pub damping: f32,
    pub brightness: f32,
    pub material: f32,
    pub mix: f32,
    pub num_modes: usize,
    channels: Vec<ChannelModes>,
    poly_voices: Vec<ModalPolyVoice>,
    pub pending_midi: Box<heapless::Vec<crate::events::TimedMidiEvent, 256>>,
    pub excitation_samples: usize,
    primary_onset_delay: usize,
    primary_hold_samples: usize,
    primary_note: Option<(u8, u8)>,
    primary_released: bool,
    primary_steal_rem: u32,
    primary_steal_total: u32,
    primary_last_wet: [f32; 2],
    primary_steal_wet: [f32; 2],
    voice_age_counter: u64,
    strike_sample_idx: usize,
    strike_noise_phase: f32,
    strike_noise_prev: (f32, f32),
    strike_noise_next: (f32, f32),
    pub last_velocity: f32,
    rng: fast_rands::StdRand,
    cached_material: Option<Material>,
    midi_freq_override: Option<f32>,
    param_freq: f32,
    runtime_freq_dirty: bool,
    last_input_freq: f32,
    pub smoothed_mix: f32,
    pub smoothed_gain: f32,
    pub damping_smoother: ParameterSmoother,
    pub brightness_smoother: ParameterSmoother,
    last_smoother_sr: f32,
    pub smoother_initialized: bool,
    pub tuning_table: Option<alloc::sync::Arc<crate::tuning::Tuning>>,
}

impl Default for ModalSynthNode {
    fn default() -> Self {
        Self::new()
    }
}

impl ModalSynthNode {
    /// Creates a pre-allocated 8-voice polyphonic [`ModalSynthNode`] ready for zero-RT-alloc audio processing.
    #[must_use]
    pub fn new() -> Self {
        let mut channels = Vec::with_capacity(PREALLOC_CHANNELS);
        channels.resize_with(PREALLOC_CHANNELS, ChannelModes::default);
        let default_sr = crate::constants::DEFAULT_SAMPLE_RATE;
        let mut node = Self {
            gain: DEFAULT_GAIN,
            freq: crate::constants::DEFAULT_REFERENCE_FREQUENCY,
            damping: DEFAULT_DAMPING,
            brightness: DEFAULT_BRIGHTNESS,
            material: 0.0,
            mix: DEFAULT_MIX,
            num_modes: DEFAULT_NUM_MODES,
            channels,
            poly_voices: alloc_modal_poly_voices(),
            pending_midi: Box::new(heapless::Vec::new()),
            excitation_samples: 0,
            primary_onset_delay: 0,
            primary_hold_samples: 0,
            primary_note: None,
            primary_released: false,
            primary_steal_rem: 0,
            primary_steal_total: 1,
            primary_last_wet: [0.0; 2],
            primary_steal_wet: [0.0; 2],
            voice_age_counter: 0,
            strike_sample_idx: 0,
            strike_noise_phase: 1.0,
            strike_noise_prev: (0.0, 0.0),
            strike_noise_next: (0.0, 0.0),
            last_velocity: DEFAULT_LAST_VELOCITY,
            rng: fast_rands::StdRand::with_seed(u64::from(DEFAULT_RAND_SEED)),
            cached_material: None,
            midi_freq_override: None,
            param_freq: crate::constants::DEFAULT_REFERENCE_FREQUENCY,
            runtime_freq_dirty: false,
            last_input_freq: f32::NAN,
            smoothed_mix: DEFAULT_MIX,
            smoothed_gain: DEFAULT_GAIN,
            damping_smoother: ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_DAMPING,
                MODAL_PARAM_SMOOTH_SECS,
                default_sr,
            ),
            brightness_smoother: ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_BRIGHTNESS,
                MODAL_PARAM_SMOOTH_SECS,
                default_sr,
            ),
            last_smoother_sr: default_sr,
            smoother_initialized: false,
            tuning_table: None,
        };
        node.apply_material_preset();
        node
    }

    /// Pre-allocate per-channel and 8-voice polyphonic state before real-time `process()`.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::sample_rate_f32(sample_rate).max(1.0);
        self.damping_smoother
            .set_alpha_from_time_constant_f32(MODAL_PARAM_SMOOTH_SECS, sr);
        self.brightness_smoother
            .set_alpha_from_time_constant_f32(MODAL_PARAM_SMOOTH_SECS, sr);
        self.last_smoother_sr = sr;
        if self.channels.len() < PREALLOC_CHANNELS {
            self.channels
                .resize_with(PREALLOC_CHANNELS, ChannelModes::default);
            self.cached_material = None;
            self.apply_material_preset();
        }
        if self.poly_voices.len() < MAX_POLY_MODAL_VOICES {
            self.poly_voices
                .resize_with(MAX_POLY_MODAL_VOICES, ModalPolyVoice::default);
        }
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        let Some(v) = value.as_control() else {
            return;
        };
        if !v.is_finite() {
            return;
        }
        match name {
            "gain" | "vol" | "volume" | "level" => self.gain = v.clamp(0.0, 16.0),
            "num_modes" => self.num_modes = (v as usize).clamp(1, MAX_MODES),
            "pitch" | "freq" | "frequency" => {
                self.freq = v.clamp(20.0, 20_000.0);
                self.param_freq = self.freq;
                self.runtime_freq_dirty = false;
                self.midi_freq_override = None;
                self.last_input_freq = self.freq;
            }
            "decay" | "damp" | "damping" => {
                self.damping = v.clamp(0.0, 1.0);
                self.damping_smoother.set_target(self.damping);
            }
            "bright" | "brightness" => {
                self.brightness = v.clamp(0.0, 1.0);
                self.brightness_smoother.set_target(self.brightness);
            }
            "material" | "mat" => {
                self.material = v.clamp(0.0, MAX_MATERIAL_VALUE);
                self.cached_material = None;
            }
            _ => {}
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        match name {
            "gain" | "vol" | "volume" | "level" => {
                Some(crate::graph::DataValue::Control(self.gain))
            }
            "num_modes" => Some(crate::graph::DataValue::Control(self.num_modes as f32)),
            "pitch" => Some(crate::graph::DataValue::Control(self.freq)),
            "decay" | "damp" | "damping" => Some(crate::graph::DataValue::Control(self.damping)),
            "bright" | "brightness" => Some(crate::graph::DataValue::Control(self.brightness)),
            "material" | "mat" => Some(crate::graph::DataValue::Control(self.material)),
            _ => None,
        }
    }

    fn extend_pending_midi(&mut self, events: &[crate::events::TimedMidiEvent]) {
        let avail = self.pending_midi.capacity() - self.pending_midi.len();
        let take = events.len().min(avail);
        if let Err(err) = self.pending_midi.extend_from_slice(&events[..take]) {
            crate::logging::warn!("ModalSynth: pending_midi overflow: {err:?}");
        } else if take < events.len() {
            crate::logging::warn!("ModalSynth: pending_midi truncated overflow events");
        }
    }

    pub fn handle_midi_event_impl(&mut self, event: crate::events::TimedMidiEvent) {
        if let Err(err) = self.pending_midi.push(event) {
            crate::logging::warn!("ModalSynth: pending_midi full, dropping event: {err:?}");
        }
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        use crate::buffer_pool::Poolable;
        match message {
            crate::graph::GraphMessage::MidiEvent(events) => {
                self.extend_pending_midi(&events);
                crate::events::TimedMidiEvent::return_to_global(events);
            }
            crate::graph::GraphMessage::TriggerNote { note, velocity } => {
                self.handle_midi_event_impl(crate::events::TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity,
                    },
                });
            }
            crate::graph::GraphMessage::ReleaseNote { note } => {
                self.handle_midi_event_impl(crate::events::TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel: 0,
                        note,
                        velocity: 0.0,
                    },
                });
            }
            crate::graph::GraphMessage::HardStop => {
                self.silence_all_voices();
                self.pending_midi.clear();
            }
            crate::graph::GraphMessage::KillLowestPriorityVoice => {
                if let Some((idx, _)) = self
                    .poly_voices
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.active)
                    .min_by_key(|(_, v)| (!v.released, v.age))
                {
                    self.poly_voices[idx].clear();
                } else {
                    self.silence_all_voices();
                    self.pending_midi.clear();
                }
            }
            crate::graph::GraphMessage::LoadScl { data } => {
                crate::modules::tuning_helpers::apply_load_scl(&mut self.tuning_table, &data);
            }
            crate::graph::GraphMessage::LoadKbm { data } => {
                crate::modules::tuning_helpers::apply_load_kbm(&mut self.tuning_table, &data);
            }
            _ => {
                crate::logging::debug!("[ModalSynthNode] Ignoring unhandled message: {message:?}");
            }
        }
    }

    fn silence_all_voices(&mut self) {
        for ch_modes in &mut self.channels {
            for m in &mut ch_modes.modes {
                m.y1 = 0.0;
                m.y2 = 0.0;
            }
        }
        for pv in &mut self.poly_voices {
            pv.clear();
        }
        self.excitation_samples = 0;
        self.primary_onset_delay = 0;
        self.primary_hold_samples = 0;
        self.primary_note = None;
        self.primary_released = false;
        self.primary_steal_rem = 0;
        self.primary_last_wet = [0.0; 2];
        self.primary_steal_wet = [0.0; 2];
        self.strike_sample_idx = 0;
        self.midi_freq_override = None;
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    #[must_use]
    pub fn active_voices_impl(&self) -> u32 {
        let primary = u32::from(self.excitation_samples > 0 || self.primary_hold_samples > 0);
        let poly = self.poly_voices.iter().filter(|v| v.active).count() as u32;
        primary + poly
    }

    pub const fn get_midi_output_impl(
        &mut self,
    ) -> Option<alloc::vec::Vec<crate::events::TimedMidiEvent>> {
        None
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    /// Resets all modal resonator delay states, polyphonic voices, counters, and RNG seed.
    pub fn reset_impl(&mut self) {
        self.silence_all_voices();
        if self.runtime_freq_dirty {
            self.freq = self.param_freq;
            self.runtime_freq_dirty = false;
        }
        self.voice_age_counter = 0;
        self.strike_noise_phase = 1.0;
        self.strike_noise_prev = (0.0, 0.0);
        self.strike_noise_next = (0.0, 0.0);
        self.last_velocity = DEFAULT_LAST_VELOCITY;
        self.pending_midi.clear();
        self.last_input_freq = f32::NAN;
        self.rng = fast_rands::StdRand::with_seed(u64::from(DEFAULT_RAND_SEED));
        self.smoothed_mix = DEFAULT_MIX;
        self.smoothed_gain = DEFAULT_GAIN;
        self.damping_smoother.set_immediate(self.damping);
        self.brightness_smoother.set_immediate(self.brightness);
        self.smoother_initialized = false;
    }

    fn apply_material_preset(&mut self) {
        if self.channels.is_empty() {
            return;
        }
        let mat = self.material_enum();
        if self.cached_material == Some(mat) {
            return;
        }
        self.cached_material = Some(mat);
        let ratios = mat.mode_ratios();
        let amps = mat.mode_amplitudes();
        let decays = mat.mode_decays();
        for ch_modes in &mut self.channels {
            for (i, m) in ch_modes.modes.iter_mut().enumerate() {
                m.ratio = ratios[i];
                m.amplitude = amps[i];
                m.decay_mult = decays[i];
            }
        }
    }

    #[must_use]
    fn resolve_note_freq(&self, note: u8) -> f32 {
        if let Some(ref tuning) = self.tuning_table {
            let f = tuning.note_to_freq(note);
            if f > 0.0 && f.is_finite() {
                return f;
            }
        }
        crate::fast_math::midi_note_to_freq(note)
    }

    #[must_use]
    fn should_reclaim_released_primary(&self, note: u8, channel: u8) -> bool {
        if !self.primary_released || self.poly_voices.len() < MAX_POLY_MODAL_VOICES {
            return false;
        }
        !self
            .poly_voices
            .iter()
            .any(|v| !v.active || v.released || (v.note == note && v.midi_channel == channel))
    }

    fn trigger_primary_note(
        &mut self,
        (note, channel, velocity): (u8, u8, f32),
        (onset_delay, sample_rate, was_ringing): (usize, f32, bool),
    ) {
        use fast_rands::Rand;
        let switching_note = was_ringing && self.primary_note != Some((note, channel));
        if switching_note {
            let xfade = ((sample_rate * PRIMARY_STEAL_XFADE_S) as u32)
                .clamp(MIN_PRIMARY_STEAL_SAMPLES, MAX_PRIMARY_STEAL_SAMPLES);
            self.primary_steal_wet = self.primary_last_wet;
            self.primary_steal_total = xfade;
            self.primary_steal_rem = xfade;
            for ch_modes in &mut self.channels {
                for m in &mut ch_modes.modes {
                    m.y1 = 0.0;
                    m.y2 = 0.0;
                }
            }
        }
        let note_freq = self.resolve_note_freq(note);
        if !self.runtime_freq_dirty {
            self.param_freq = self.freq;
            self.runtime_freq_dirty = true;
        }
        self.midi_freq_override = Some(note_freq);
        self.freq = note_freq;
        self.primary_note = Some((note, channel));
        self.primary_released = false;
        self.primary_onset_delay = onset_delay;
        self.primary_hold_samples = PRIMARY_HOLD_SAMPLES;
        self.last_velocity = velocity;
        self.excitation_samples =
            (sample_rate * EXCITATION_DURATION_S).max(MIN_EXCITATION_SAMPLES) as usize;
        self.strike_sample_idx = 0;
        let c0 = ((self.rng.next() >> 40) as u32 as f32) * BIPOLAR_NOISE_SCALE - 1.0;
        let s0 = ((self.rng.next() >> 40) as u32 as f32) * BIPOLAR_NOISE_SCALE - 1.0;
        let c1 = ((self.rng.next() >> 40) as u32 as f32) * BIPOLAR_NOISE_SCALE - 1.0;
        let s1 = ((self.rng.next() >> 40) as u32 as f32) * BIPOLAR_NOISE_SCALE - 1.0;
        self.strike_noise_prev = (c0, s0);
        self.strike_noise_next = (c1, s1);
        self.strike_noise_phase = 0.0;
    }

    fn dispatch_midi_event(
        &mut self,
        ev: crate::events::TimedMidiEvent,
        sample_rate: f32,
        frames: usize,
    ) {
        let onset = (ev.timing as usize).min(frames.saturating_sub(1));
        match ev.event {
            MidiEvent::NoteOn {
                channel,
                note,
                velocity,
            } if velocity.is_finite() && velocity > 0.0 => {
                let norm_vel =
                    crate::dsp::velocity_matrix::VelocityMatrix::normalize_midi_velocity(velocity)
                        .clamp(MIN_STRIKE_VELOCITY, 1.0);
                self.voice_age_counter = self.voice_age_counter.wrapping_add(1);
                let primary_busy = self.excitation_samples > 0 || self.primary_hold_samples > 0;
                let same_as_primary = self.primary_note == Some((note, channel));
                if !primary_busy
                    || same_as_primary
                    || self.should_reclaim_released_primary(note, channel)
                {
                    self.trigger_primary_note(
                        (note, channel, norm_vel),
                        (onset, sample_rate, primary_busy),
                    );
                } else {
                    if self.poly_voices.len() < MAX_POLY_MODAL_VOICES {
                        self.poly_voices = alloc_modal_poly_voices();
                    }
                    let freq = self.resolve_note_freq(note);
                    let slot = select_modal_poly_slot(&self.poly_voices, note, channel);
                    let was_ringing = self.poly_voices[slot].active;
                    let age = self.voice_age_counter;
                    self.poly_voices[slot].trigger(
                        (note, channel, freq, norm_vel),
                        (onset, age, sample_rate, was_ringing),
                        &mut self.rng,
                    );
                }
            }
            MidiEvent::NoteOn { channel, note, .. } | MidiEvent::NoteOff { channel, note, .. } => {
                if self.primary_note == Some((note, channel)) {
                    self.primary_released = true;
                }
                for pv in &mut self.poly_voices {
                    if pv.active && pv.note == note && pv.midi_channel == channel {
                        pv.released = true;
                    }
                }
            }
            MidiEvent::ControlChange {
                channel,
                controller: MIDI_CC_ALL_SOUND_OFF,
                ..
            } => self.silence_channel_voices(channel),
            MidiEvent::ControlChange {
                channel,
                controller: MIDI_CC_ALL_NOTES_OFF,
                ..
            } => {
                if self
                    .primary_note
                    .is_some_and(|(_, ch)| channel == 0 || ch == channel)
                {
                    self.primary_released = true;
                }
                for pv in &mut self.poly_voices {
                    if pv.active && (channel == 0 || pv.midi_channel == channel) {
                        pv.released = true;
                    }
                }
            }
            _ => {}
        }
    }

    fn silence_channel_voices(&mut self, channel: u8) {
        if channel == 0 {
            self.silence_all_voices();
            return;
        }
        if self.primary_note.is_some_and(|(_, ch)| ch == channel) {
            for ch_modes in &mut self.channels {
                for m in &mut ch_modes.modes {
                    m.y1 = 0.0;
                    m.y2 = 0.0;
                }
            }
            self.excitation_samples = 0;
            self.primary_onset_delay = 0;
            self.primary_hold_samples = 0;
            self.primary_note = None;
            self.primary_released = false;
            self.primary_steal_rem = 0;
            self.primary_last_wet = [0.0; 2];
            self.primary_steal_wet = [0.0; 2];
            self.strike_sample_idx = 0;
        }
        for pv in &mut self.poly_voices {
            if pv.active && pv.midi_channel == channel {
                pv.clear();
            }
        }
    }

    fn sync_inputs_and_midi(
        &mut self,
        inputs: &mut ModalSynthNodeInputs<'_>,
        sample_rate: f32,
        frames: usize,
        pool: &mut AudioBufferPool,
    ) {
        let in_freq = inputs.freq.base();
        let explicit_change = !inputs.freq.is_constant()
            || (self.last_input_freq.is_finite() && (in_freq - self.last_input_freq).abs() > 1e-4);
        if explicit_change {
            if !self.runtime_freq_dirty {
                self.param_freq = self.freq;
                self.runtime_freq_dirty = true;
            }
            self.midi_freq_override = None;
            self.freq = in_freq;
            self.last_input_freq = in_freq;
        } else if !self.last_input_freq.is_finite() {
            self.last_input_freq = in_freq;
            if self.midi_freq_override.is_none() && (in_freq - self.freq).abs() > 1e-4 {
                if !self.runtime_freq_dirty {
                    self.param_freq = self.freq;
                    self.runtime_freq_dirty = true;
                }
                self.freq = in_freq;
            }
        }
        if inputs.damping.base().is_finite() {
            self.damping = inputs.damping.base().clamp(0.0, 1.0);
        }
        if inputs.brightness.base().is_finite() {
            self.brightness = inputs.brightness.base().clamp(0.0, 1.0);
        }
        if inputs.material.base().is_finite() {
            self.material = inputs.material.base().clamp(0.0, MAX_MATERIAL_VALUE);
        }
        if inputs.mix.base().is_finite() {
            self.mix = inputs.mix.base().clamp(0.0, 1.0);
        }
        self.apply_material_preset();

        for idx in 0..self.pending_midi.len() {
            let ev = self.pending_midi[idx];
            self.dispatch_midi_event(ev, sample_rate, frames);
        }
        self.pending_midi.clear();
        if let Some(events) = inputs.midi.take() {
            for &ev in events.as_vec() {
                self.dispatch_midi_event(ev, sample_rate, frames);
            }
            pool.return_midi_buffer(events);
        }
        if let Some(midi_freq) = self.midi_freq_override {
            self.freq = midi_freq;
        }
    }

    fn extract_material_tables(&self) -> ([f32; MAX_MODES], [f32; MAX_MODES], [f32; MAX_MODES]) {
        let (mut r, mut a, mut d) = ([0.0; MAX_MODES], [0.0; MAX_MODES], [1.0; MAX_MODES]);
        if let Some(ch0) = self.channels.first() {
            for i in 0..MAX_MODES {
                r[i] = ch0.modes[i].ratio;
                a[i] = ch0.modes[i].amplitude;
                d[i] = ch0.modes[i].decay_mult;
            }
        }
        (r, a, d)
    }

    fn render_poly_wet(
        &mut self,
        poly_wet_slice: &mut [f32],
        tables: &([f32; MAX_MODES], [f32; MAX_MODES], [f32; MAX_MODES]),
        (actual_frames, chan_count, num_modes): (usize, usize, usize),
        (damping, brightness, sample_rate): (f32, f32, f32),
        profile: poly::MalletStrikeProfile,
    ) {
        let needed = actual_frames.saturating_mul(chan_count);
        poly_wet_slice[..needed].fill(0.0);
        for pv in &mut self.poly_voices {
            if !pv.active {
                continue;
            }
            let pv_coeffs = build_mode_coeffs(
                (&tables.0, &tables.1, &tables.2),
                (pv.freq, damping, brightness, pv.velocity),
                (num_modes, sample_rate, pv.released, profile),
            );
            pv.render_add(
                &mut poly_wet_slice[..needed],
                actual_frames,
                chan_count,
                &pv_coeffs[..num_modes],
                (profile, sample_rate),
                &mut self.rng,
            );
        }
    }

    fn sync_modal_smoothers(&mut self, sample_rate: f32, was_idle: bool) {
        if !self.smoother_initialized || was_idle {
            self.damping_smoother = ParameterSmoother::new_with_time_constant_f32(
                self.damping.clamp(0.0, 1.0),
                MODAL_PARAM_SMOOTH_SECS,
                sample_rate,
            );
            self.brightness_smoother = ParameterSmoother::new_with_time_constant_f32(
                self.brightness.clamp(0.0, 1.0),
                MODAL_PARAM_SMOOTH_SECS,
                sample_rate,
            );
            self.last_smoother_sr = sample_rate;
        } else {
            if (sample_rate - self.last_smoother_sr).abs() > 0.5 {
                self.damping_smoother
                    .set_alpha_from_time_constant_f32(MODAL_PARAM_SMOOTH_SECS, sample_rate);
                self.brightness_smoother
                    .set_alpha_from_time_constant_f32(MODAL_PARAM_SMOOTH_SECS, sample_rate);
                self.last_smoother_sr = sample_rate;
            }
            self.damping_smoother
                .set_target(self.damping.clamp(0.0, 1.0));
            self.brightness_smoother
                .set_target(self.brightness.clamp(0.0, 1.0));
        }
    }

    #[inline]
    fn step_smoothed_damp_bright(&mut self, sub_frames: usize) -> (f32, f32) {
        if self.damping_smoother.is_settled() && self.brightness_smoother.is_settled() {
            return (
                self.damping_smoother.current,
                self.brightness_smoother.current,
            );
        }
        let (mut ds, mut bs) = (0.0_f32, 0.0_f32);
        for _ in 0..sub_frames {
            ds += self.damping_smoother.process();
            bs += self.brightness_smoother.process();
        }
        let inv = 1.0 / (sub_frames as f32);
        (ds * inv, bs * inv)
    }

    pub(crate) fn process(
        &mut self,
        mut inputs: ModalSynthNodeInputs,
        outputs: &mut ModalSynthNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let chan_count = context.channels;
        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);
        if self.channels.len() < chan_count {
            self.channels.resize_with(chan_count, ChannelModes::default);
            self.cached_material = None;
        }
        let was_idle = self.excitation_samples == 0
            && self.primary_hold_samples == 0
            && self.poly_voices.iter().all(|v| !v.active);
        self.sync_inputs_and_midi(&mut inputs, sample_rate, frames, pool);
        self.sync_modal_smoothers(sample_rate, was_idle);

        let mut audio_in = inputs.r#in;
        if let Some(ref mut b) = audio_in {
            b.bake_gain();
        }
        let in_raw = audio_in.as_ref().map_or(&[][..], |b| b.as_raw());
        let in_channels = audio_in.as_ref().map_or(1, |b| b.channels().max(1));

        let mut audio_out = pool.get_audio_buffer_zeroed(frames, chan_count);
        let num_modes = self.num_modes.min(MAX_MODES);
        let actual_frames = frames.min(audio_out.frames());
        let tables = self.extract_material_tables();
        let profile = mallet_profile(self.material_enum());
        let any_poly = self.poly_voices.iter().any(|v| v.active);
        let mut poly_wet_buf =
            any_poly.then(|| pool.get_audio_buffer_zeroed(actual_frames, chan_count));

        let sub_step =
            if self.damping_smoother.is_settled() && self.brightness_smoother.is_settled() {
                actual_frames.max(1)
            } else {
                MODAL_SMOOTH_SUBBLOCK_FRAMES
            };
        let out_raw = audio_out.as_raw_mut();
        let mut cur_frame = 0usize;
        while cur_frame < actual_frames {
            let sub_frames = (actual_frames - cur_frame).min(sub_step);
            let (eff_damp, eff_bright) = self.step_smoothed_damp_bright(sub_frames);
            let coeffs = build_mode_coeffs(
                (&tables.0, &tables.1, &tables.2),
                (self.freq, eff_damp, eff_bright, self.last_velocity),
                (num_modes, sample_rate, self.primary_released, profile),
            );
            let out_start = cur_frame * chan_count;
            let out_end = (cur_frame + sub_frames) * chan_count;
            let in_slice = if in_raw.is_empty() {
                &[][..]
            } else {
                let in_start = (cur_frame * in_channels).min(in_raw.len());
                &in_raw[in_start..]
            };
            if let Some(ref mut pw_buf) = poly_wet_buf {
                let pw_slice = &mut pw_buf.as_raw_mut()[out_start..out_end];
                self.render_poly_wet(
                    pw_slice,
                    &tables,
                    (sub_frames, chan_count, num_modes),
                    (eff_damp, eff_bright, sample_rate),
                    profile,
                );
            }
            let pw_opt = poly_wet_buf
                .as_ref()
                .map(|b| &b.as_raw()[out_start..out_end]);
            self.render_primary_and_mix(
                &mut out_raw[out_start..out_end],
                (in_slice, in_channels, chan_count, sub_frames),
                (&coeffs, num_modes, profile, sample_rate),
                pw_opt,
            );
            cur_frame += sub_frames;
        }
        if let Some(pw_buf) = poly_wet_buf {
            pool.return_audio_buffer(pw_buf);
        }
        outputs.set_out(audio_out, pool);
        if let Some(audio_in) = audio_in {
            pool.return_audio_buffer(audio_in);
        }
    }

    fn render_primary_and_mix(
        &mut self,
        out_raw: &mut [f32],
        (in_raw, in_channels, chan_count, actual_frames): (&[f32], usize, usize, usize),
        (coeffs, num_modes, profile, sample_rate): (
            &[ModeCoefficients; MAX_MODES],
            usize,
            poly::MalletStrikeProfile,
            f32,
        ),
        poly_wet_opt: Option<&[f32]>,
    ) {
        let target_mix = self.mix.clamp(0.0, 1.0);
        let target_gain = self.gain;
        if !self.smoother_initialized {
            self.smoothed_mix = target_mix;
            self.smoothed_gain = target_gain;
            self.smoother_initialized = true;
        }
        let smooth_alpha = 1.0 - libm::expf(-1.0 / (SMOOTH_TAU_S * sample_rate));
        let mut primary_peak = 0.0_f64;

        for i in 0..actual_frames {
            self.smoothed_mix += smooth_alpha * (target_mix - self.smoothed_mix);
            self.smoothed_gain += smooth_alpha * (target_gain - self.smoothed_gain);
            let mix = self.smoothed_mix;
            let dry_w = 1.0 - mix;
            let gain = self.smoothed_gain;
            let (exciting, common, side) = if i >= self.primary_onset_delay {
                advance_mallet_strike(
                    &mut self.excitation_samples,
                    &mut self.strike_sample_idx,
                    &mut self.strike_noise_phase,
                    &mut self.strike_noise_prev,
                    &mut self.strike_noise_next,
                    &mut self.rng,
                    (profile, sample_rate),
                )
            } else {
                (false, 0.0, 0.0)
            };

            let steal_w = if self.primary_steal_rem > 0 {
                let u = (self.primary_steal_rem as f32) / (self.primary_steal_total.max(1) as f32);
                self.primary_steal_rem -= 1;
                0.5 * (1.0 - libm::cosf(core::f32::consts::PI * u))
            } else {
                0.0
            };
            for ch in 0..chan_count {
                let raw_dry = if in_raw.is_empty() {
                    0.0
                } else {
                    in_raw[(i * in_channels + (ch % in_channels)).min(in_raw.len() - 1)]
                };
                let x_dry = if raw_dry.is_finite() { raw_dry } else { 0.0 };
                let x = if exciting {
                    let sign = if ch % 2 == 0 { -1.0 } else { 1.0 };
                    x_dry + (common + sign * side) * STRIKE_VELOCITY_SCALE * self.last_velocity
                } else {
                    x_dry
                };
                let x_f64 = if x.is_finite() { f64::from(x) } else { 0.0 };
                let mut y_total = 0.0_f64;
                for (c, m) in coeffs[..num_modes]
                    .iter()
                    .zip(&mut self.channels[ch].modes[..num_modes])
                {
                    let y = c.drive * x_f64 + c.c1 * m.y1 - c.c2 * m.y2;
                    if y.is_finite() {
                        m.y2 = m.y1;
                        m.y1 = y;
                        y_total += y;
                    } else {
                        m.y1 = 0.0;
                        m.y2 = 0.0;
                    }
                }
                primary_peak = primary_peak.max(y_total.abs());
                let prim_y = (y_total as f32) + self.primary_steal_wet[ch & 1] * steal_w;
                if ch < 2 {
                    self.primary_last_wet[ch] = prim_y;
                }
                let idx = i * chan_count + ch;
                let poly_y = poly_wet_opt.map_or(0.0, |pw| pw[idx]);
                let wet = prim_y + poly_y;
                let out_val = (x_dry * dry_w + wet * mix) * gain;
                out_raw[idx] = if out_val.is_finite() { out_val } else { 0.0 };
            }
        }
        self.primary_onset_delay = self.primary_onset_delay.saturating_sub(actual_frames);
        if self.excitation_samples > 0 || primary_peak > MODAL_SILENCE_EPS {
            self.primary_hold_samples = PRIMARY_HOLD_SAMPLES;
        } else {
            self.primary_hold_samples = self.primary_hold_samples.saturating_sub(actual_frames);
            if self.primary_hold_samples == 0 {
                self.primary_note = None;
                self.primary_released = false;
            }
        }
    }
}
