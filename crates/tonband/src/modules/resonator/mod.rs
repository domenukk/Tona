use alloc::{boxed::Box, vec, vec::Vec};

use crate::{
    fast_math::FastMathExt,
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext},
};

const NUM_PARTIALS: usize = 16;
#[cfg(any(target_os = "none", feature = "embedded-dsp"))]
const PREALLOC_RESONATOR_CHANNELS: usize = crate::buffer_pool::MAX_CHANNELS;
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const PREALLOC_RESONATOR_CHANNELS: usize = 8;
const DEFAULT_FREQ_HZ: f32 = 440.0;
const MIN_FREQ_HZ: f32 = 20.0;
const MAX_PARAM_FREQ_HZ: f32 = 20_000.0;
const MAX_PITCH_OFFSET_ST: f32 = 24.0;
const DEFAULT_DECAY: f32 = 0.5;
const DEFAULT_BRIGHTNESS: f32 = 0.5;
const DEFAULT_DAMPING: f32 = 0.5;
const DEFAULT_POSITION: f32 = 0.5;
const DEFAULT_VELOCITY: f32 = 1.0;
const MIN_NOTE_VELOCITY: f32 = 0.05;
const MIN_RESONATOR_SR_HZ: f32 = 8_000.0;
const MAX_RESONATOR_SR_HZ: f32 = 384_000.0;
const DEFAULT_RAND_SEED: u32 = 42;
const MAX_POLE_RADIUS: f32 = 0.9999;
const DC_BLOCKER_CUTOFF_HZ: f32 = 3.8;
const MIN_MODAL_SIN_W: f32 = 0.025;
const RING_ENERGY_SILENCE_SQ: f32 = 1.0e-12;
const SILENT_INPUT_EPSILON: f32 = 1.0e-7;
const UNSET_PARAM_BITS: u32 = u32::MAX;
const REFERENCE_EXCITATION_SAMPLES: f32 = 44.0;
const EXCITER_PULSE_GAIN: f32 = 0.24;
const EXCITER_MID_NOISE_GAIN: f32 = 0.08;
const EXCITER_SIDE_NOISE_GAIN: f32 = 0.025;
const STRUCTURE_SPLIT: f32 = 0.5;
const STRUCTURE_LOW_EXP_SLOPE: f32 = 0.16;
const STRUCTURE_LOW_EXP_HALF: f32 = 1.0 + STRUCTURE_SPLIT * STRUCTURE_LOW_EXP_SLOPE;
const STRUCTURE_HIGH_EXP_SLOPE: f32 = (2.0 - STRUCTURE_LOW_EXP_HALF) / (1.0 - STRUCTURE_SPLIT);
const STIFFNESS_INHARMONIC_COEFF: f32 = 0.0001;
const LCG_MULTIPLIER: u32 = 1_103_515_245;
const LCG_INCREMENT: u32 = 12_345;
/// Stereo modal spread weights preserving exact `0.5 * (L + R) == 1.0` mono-sum unity gain
/// and equal L/R channel energy (`0` phase cancellation, `< 0.5 dB` L/R balance delta).
const STEREO_MODAL_QUAD_SPREAD: f32 = 0.24;
const STEREO_OVERTONE_MAJOR_GAIN: f32 = 1.34;
const STEREO_OVERTONE_MINOR_GAIN: f32 = 0.66;
const STEREO_RIGHT_DETUNE_RATIO: f32 = 0.0015;

/// Output gain applied to the summed partial bank.
///
/// The 16-partial resonator bank uses Coupled-Form 2-pole resonators whose radius is clamped just
/// below unity (`r <= 0.9999`) with acoustic thermoelastic HF damping and Nyquist
/// taper. This value (`+3.5 dB` over `0.0052`) gives default-velocity modal bell
/// strikes full studio presence while preserving generous master true-peak headroom.
const OUTPUT_GAIN: f32 = 0.0061;

/// Single-precision Coupled-Form (state-space rotation) 2-pole modal resonator.
///
/// State update:
/// `s1' = c * s1 - s * s2 + g * x`
/// `s2' = s * s1 + c * s2`
/// where `c = r * cos(w0)` and `s = r * sin(w0)`. Pole radius `sqrt(c^2 + s^2) = r`
/// retains accuracy down to `20 Hz` at high `Q` in single-precision `f32` without
/// Direct-Form `1 - cos(w0)` cancellation or software `f64`.
#[derive(Debug, Clone, Copy, Default)]
pub struct PartialResonator {
    s1: f32,
    s2: f32,
    f: f32,
    r: f32,
    g: f32,
    g2: f32,
    c: f32,
    s: f32,
}

#[derive(Debug, Clone, Copy)]
struct ResonatorParamsCache {
    freq_bits: u32,
    pitch_bits: u32,
    decay_bits: u32,
    structure_bits: u32,
    brightness_bits: u32,
    damping_bits: u32,
    position_bits: u32,
    stiffness_bits: u32,
    sample_rate_bits: u32,
    channels: usize,
}

impl Default for ResonatorParamsCache {
    fn default() -> Self {
        Self {
            freq_bits: UNSET_PARAM_BITS,
            pitch_bits: UNSET_PARAM_BITS,
            decay_bits: UNSET_PARAM_BITS,
            structure_bits: UNSET_PARAM_BITS,
            brightness_bits: UNSET_PARAM_BITS,
            damping_bits: UNSET_PARAM_BITS,
            position_bits: UNSET_PARAM_BITS,
            stiffness_bits: UNSET_PARAM_BITS,
            sample_rate_bits: UNSET_PARAM_BITS,
            channels: 0,
        }
    }
}

use audio_engine_macros::audio_node;

/// `ResonatorNode` struct.
#[derive(Debug)]
#[audio_node]
#[node(name = "Resonator", doc = "docs/modules/resonator.md", source)]
#[inputs(
    r#in(Audio, required, doc = "Excitation Input"),
    freq(
        Audio,
        Control,
        default = 440.0,
        min = 20.0,
        max = 10000.0,
        unit = "Hz",
        doc = "Fundamental Frequency"
    ),
    structure(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Inharmonicity"),
    brightness(
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "High Frequency Decay"
    ),
    damping(Control, default = 0.5, min = 0.0, max = 1.0, doc = "Global Decay"),
    position(
        Control,
        default = 0.5,
        min = 0.0,
        max = 1.0,
        doc = "Excitation Position"
    ),
    midi(Midi, doc = "MIDI Input"),
    stiffness(
        Control,
        default = 0.0,
        min = 0.0,
        max = 1.0,
        doc = "Stiffness (Inharmonicity)"
    ),
    coupling(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Mode Coupling")
)]
#[outputs(out(Audio, required, doc = "Mono/Stereo Output"))]
pub struct ResonatorNode {
    /// The `freq`.
    pub freq: f32,
    /// Semitone offset applied to the fundamental frequency (`-24.0..=24.0`).
    pub pitch_offset: f32,
    /// Global decay time control (`0.0..=1.0`, distinct from HF `damping`).
    pub decay: f32,
    /// `ure` struct.
    pub structure: f32,
    /// The `brightness`.
    pub brightness: f32,
    /// The `damping`.
    pub damping: f32,
    /// The `position`.
    pub position: f32,
    /// Stiffness of the resonating body (0.0–1.0).
    pub stiffness: f32,
    /// Coupling between resonator modes (0.0–1.0).
    pub coupling: f32,
    pub partials: Vec<[PartialResonator; NUM_PARTIALS]>,
    /// The `pending_midi`.
    pub pending_midi: Box<heapless::Vec<crate::events::TimedMidiEvent, 256>>,
    /// The `excitation_samples`.
    pub excitation_samples: usize,
    /// Total duration (in samples) of the active strike excitation burst.
    excitation_total: usize,
    /// Normalized velocity of the most recent MIDI `NoteOn` event (`0.0..=1.0`).
    pub last_velocity: f32,
    pub rand_seed: u32,
    /// Last frequency at which partials were recalculated (for throttling).
    last_update_freq: f32,
    param_freq: f32,
    runtime_freq_dirty: bool,
    params_cache: ResonatorParamsCache,
    is_ringing: bool,
    pub dc_x1: Vec<f32>,
    pub dc_y1: Vec<f32>,
    /// Optional Scala (`.scl` / `.kbm`) microtuning table applied to MIDI `NoteOn` pitch resolution.
    pub tuning_table: Option<alloc::sync::Arc<crate::tuning::Tuning>>,
    block_midi_scratch: Vec<crate::events::TimedMidiEvent>,
}

#[inline]
const fn sanitize_finite(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

#[inline]
const fn sanitize_clamped(v: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback
    }
}

impl Default for ResonatorNode {
    fn default() -> Self {
        Self {
            freq: DEFAULT_FREQ_HZ,
            pitch_offset: 0.0,
            decay: DEFAULT_DECAY,
            structure: 0.0,
            brightness: DEFAULT_BRIGHTNESS,
            damping: DEFAULT_DAMPING,
            position: DEFAULT_POSITION,
            stiffness: 0.0,
            coupling: 0.0,
            partials: vec![
                [PartialResonator::default(); NUM_PARTIALS];
                PREALLOC_RESONATOR_CHANNELS
            ],
            pending_midi: Box::new(heapless::Vec::new()),
            excitation_samples: 0,
            excitation_total: 0,
            last_velocity: DEFAULT_VELOCITY,
            rand_seed: DEFAULT_RAND_SEED,
            last_update_freq: 0.0,
            param_freq: DEFAULT_FREQ_HZ,
            runtime_freq_dirty: false,
            params_cache: ResonatorParamsCache::default(),
            is_ringing: false,
            dc_x1: vec![0.0; PREALLOC_RESONATOR_CHANNELS],
            dc_y1: vec![0.0; PREALLOC_RESONATOR_CHANNELS],
            tuning_table: None,
            block_midi_scratch: Vec::with_capacity(
                crate::dsp::sub_block_slicer::MAX_EVENTS_PER_BLOCK,
            ),
        }
    }
}

impl ResonatorNode {
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        if self.partials.len() < PREALLOC_RESONATOR_CHANNELS {
            self.partials.resize_with(PREALLOC_RESONATOR_CHANNELS, || {
                [PartialResonator::default(); NUM_PARTIALS]
            });
        }
        if self.dc_x1.len() < PREALLOC_RESONATOR_CHANNELS {
            self.dc_x1.resize(PREALLOC_RESONATOR_CHANNELS, 0.0);
        }
        if self.dc_y1.len() < PREALLOC_RESONATOR_CHANNELS {
            self.dc_y1.resize(PREALLOC_RESONATOR_CHANNELS, 0.0);
        }
        self.silence_state();
        self.params_cache = ResonatorParamsCache::default();
        let raw_sr = crate::fast_math::positive_f64_to_f32(sample_rate);
        let sr = if raw_sr.is_finite() && raw_sr >= MIN_RESONATOR_SR_HZ {
            raw_sr.min(MAX_RESONATOR_SR_HZ)
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        let init_channels = self.partials.len();
        self.update_partials(sr, init_channels);
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        let Some(v) = value.as_control().filter(|x| x.is_finite()) else {
            return;
        };
        match name {
            "freq" | "frequency" => {
                self.freq = v.clamp(MIN_FREQ_HZ, MAX_PARAM_FREQ_HZ);
                self.param_freq = self.freq;
                self.runtime_freq_dirty = false;
                self.last_update_freq = 0.0;
            }
            "pitch_offset" => {
                self.pitch_offset = v.clamp(-MAX_PITCH_OFFSET_ST, MAX_PITCH_OFFSET_ST);
                self.last_update_freq = 0.0;
            }
            "pitch" => {
                if (-MAX_PITCH_OFFSET_ST..=MAX_PITCH_OFFSET_ST).contains(&v) {
                    self.pitch_offset = v;
                } else {
                    let clamped = v.clamp(MIN_FREQ_HZ, MAX_PARAM_FREQ_HZ);
                    self.freq = clamped;
                    self.param_freq = clamped;
                    self.runtime_freq_dirty = false;
                    self.pitch_offset = 0.0;
                }
                self.last_update_freq = 0.0;
            }
            "decay" => {
                self.decay = v.clamp(0.0, 1.0);
                self.last_update_freq = 0.0;
            }
            "damp" | "damping" => {
                self.damping = v.clamp(0.0, 1.0);
                self.last_update_freq = 0.0;
            }
            "bright" | "brightness" => {
                self.brightness = v.clamp(0.0, 1.0);
                self.last_update_freq = 0.0;
            }
            "material" | "structure" => {
                self.structure = v.clamp(0.0, 1.0);
                self.last_update_freq = 0.0;
            }
            "stiffness" => {
                self.stiffness = v.clamp(0.0, 1.0);
                self.last_update_freq = 0.0;
            }
            "coupling" => self.coupling = v.clamp(0.0, 1.0),
            "position" => {
                self.position = v.clamp(0.0, 1.0);
                self.last_update_freq = 0.0;
            }
            _ => {}
        }
    }

    /// Retrieve UI parameter aliases.
    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        match name {
            "pitch_offset" => Some(crate::graph::DataValue::Control(self.pitch_offset)),
            "pitch" => Some(crate::graph::DataValue::Control(
                if self.pitch_offset.abs() > 1e-6 {
                    self.pitch_offset
                } else {
                    self.freq
                },
            )),
            "decay" => Some(crate::graph::DataValue::Control(self.decay)),
            "damp" | "damping" => Some(crate::graph::DataValue::Control(self.damping)),
            "bright" => Some(crate::graph::DataValue::Control(self.brightness)),
            "material" => Some(crate::graph::DataValue::Control(self.structure)),
            "stiffness" => Some(crate::graph::DataValue::Control(self.stiffness)),
            "coupling" => Some(crate::graph::DataValue::Control(self.coupling)),
            "position" => Some(crate::graph::DataValue::Control(self.position)),
            _ => None,
        }
    }

    pub fn handle_midi_event_impl(&mut self, event: crate::events::TimedMidiEvent) {
        if self.pending_midi.push(event).is_err() {
            if crate::dsp::sub_block_slicer::is_note_release_event(&event.event)
                && let Some(evict_idx) = self.pending_midi.iter().rposition(|slot| {
                    !crate::dsp::sub_block_slicer::is_note_release_event(&slot.event)
                })
            {
                let last_idx = self.pending_midi.len() - 1;
                self.pending_midi.copy_within((evict_idx + 1).., evict_idx);
                self.pending_midi[last_idx] = event;
            } else {
                crate::logging::warn!("Resonator: pending_midi full, dropping event");
            }
        }
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        use crate::buffer_pool::Poolable;
        match message {
            crate::graph::GraphMessage::MidiEvent(events) => {
                for &ev in &events {
                    self.handle_midi_event_impl(ev);
                }
                crate::events::TimedMidiEvent::return_to_global(events);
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
                self.handle_midi_event_impl(crate::events::TimedMidiEvent {
                    timing: 0,
                    event: crate::events::MidiEvent::NoteOff {
                        channel: 0,
                        note,
                        velocity: 0.0,
                    },
                });
            }
            crate::graph::GraphMessage::HardStop
            | crate::graph::GraphMessage::KillLowestPriorityVoice => {
                self.silence_state();
                self.pending_midi.clear();
            }
            crate::graph::GraphMessage::LoadScl { data } => {
                crate::modules::tuning_helpers::apply_load_scl(&mut self.tuning_table, &data);
            }
            crate::graph::GraphMessage::LoadKbm { data } => {
                crate::modules::tuning_helpers::apply_load_kbm(&mut self.tuning_table, &data);
            }
            _ => {
                crate::logging::debug!("[ResonatorNode] Ignoring unhandled message: {message:?}");
            }
        }
    }

    fn silence_state(&mut self) {
        for channel_partials in &mut self.partials {
            for partial in channel_partials.iter_mut() {
                partial.s1 = 0.0;
                partial.s2 = 0.0;
            }
        }
        self.excitation_samples = 0;
        self.excitation_total = 0;
        self.is_ringing = false;
        self.dc_x1.fill(0.0);
        self.dc_y1.fill(0.0);
    }

    fn partition_pending_midi(
        &mut self,
        frames: usize,
        out_events: &mut Vec<crate::events::TimedMidiEvent>,
    ) {
        out_events.clear();
        let mut write_idx = 0usize;
        for read_idx in 0..self.pending_midi.len() {
            let mut ev = self.pending_midi[read_idx];
            if (ev.timing as usize) < frames {
                crate::dsp::sub_block_slicer::push_vec_clamped_preserving_releases(out_events, ev);
            } else {
                ev.timing = ev.timing.saturating_sub(frames as u32);
                self.pending_midi[write_idx] = ev;
                write_idx += 1;
            }
        }
        self.pending_midi.truncate(write_idx);
        crate::dsp::sub_block_slicer::sort_midi_events_in_place(out_events, frames);
    }

    fn apply_slice_midi_events(
        &mut self,
        events: &[crate::events::TimedMidiEvent],
        sample_rate: f32,
        active_channels: usize,
        base_freq: &mut f32,
    ) {
        use crate::{
            dsp::{
                sub_block_slicer::{MIDI_CC_ALL_NOTES_OFF, MIDI_CC_ALL_SOUND_OFF},
                velocity_matrix::VelocityMatrix,
            },
            events::MidiEvent,
        };
        let excitation_len = (sample_rate * 0.001) as usize;
        for ev in events {
            match ev.event {
                MidiEvent::NoteOn { note, velocity, .. }
                    if velocity.is_finite() && velocity > 0.0 =>
                {
                    let norm_vel = VelocityMatrix::normalize_midi_velocity(velocity)
                        .clamp(MIN_NOTE_VELOCITY, 1.0);
                    let raw_freq = if let Some(ref tuning) = self.tuning_table {
                        let tf = tuning.note_to_freq(note);
                        if tf.is_finite() && tf > 0.0 {
                            tf
                        } else {
                            crate::fast_math::midi_note_to_freq(note)
                        }
                    } else {
                        crate::fast_math::midi_note_to_freq(note)
                    };
                    if raw_freq.is_finite() && raw_freq > 0.0 {
                        if !self.runtime_freq_dirty {
                            self.param_freq = self.freq;
                            self.runtime_freq_dirty = true;
                        }
                        self.freq = raw_freq.clamp(MIN_FREQ_HZ, MAX_PARAM_FREQ_HZ);
                        *base_freq = self.freq;
                    }
                    self.last_velocity = norm_vel;
                    self.excitation_samples = excitation_len;
                    self.excitation_total = excitation_len.max(1);
                    if excitation_len > 0 {
                        self.is_ringing = true;
                    }
                    self.update_partials(sample_rate, active_channels);
                    self.last_update_freq = sanitize_finite(
                        self.freq * (2.0_f32).fast_powf(self.pitch_offset * (1.0 / 12.0)),
                        DEFAULT_FREQ_HZ,
                    );
                }
                MidiEvent::ControlChange {
                    controller: MIDI_CC_ALL_SOUND_OFF | MIDI_CC_ALL_NOTES_OFF,
                    ..
                } => {
                    self.silence_state();
                }
                _ => {}
            }
        }
    }

    #[must_use]
    pub fn active_voices_impl(&self) -> u32 {
        u32::from(!self.pending_midi.is_empty() || self.excitation_samples > 0 || self.is_ringing)
    }

    pub fn reset_impl(&mut self) {
        for channel_partials in &mut self.partials {
            *channel_partials = [PartialResonator::default(); NUM_PARTIALS];
        }
        if self.runtime_freq_dirty {
            self.freq = self.param_freq;
            self.runtime_freq_dirty = false;
        }
        self.excitation_samples = 0;
        self.excitation_total = 0;
        self.last_velocity = DEFAULT_VELOCITY;
        self.rand_seed = DEFAULT_RAND_SEED;
        self.last_update_freq = 0.0;
        self.params_cache = ResonatorParamsCache::default();
        self.is_ringing = false;
        self.pending_midi.clear();
        self.block_midi_scratch.clear();
        self.dc_x1.fill(0.0);
        self.dc_y1.fill(0.0);
    }

    const fn current_params_cache(
        &self,
        sample_rate: f32,
        channels: usize,
    ) -> ResonatorParamsCache {
        ResonatorParamsCache {
            freq_bits: self.freq.to_bits(),
            pitch_bits: self.pitch_offset.to_bits(),
            decay_bits: self.decay.to_bits(),
            structure_bits: self.structure.to_bits(),
            brightness_bits: self.brightness.to_bits(),
            damping_bits: self.damping.to_bits(),
            position_bits: self.position.to_bits(),
            stiffness_bits: self.stiffness.to_bits(),
            sample_rate_bits: sample_rate.to_bits(),
            channels,
        }
    }

    const fn params_match_cache(&self, next: &ResonatorParamsCache) -> bool {
        let cur = &self.params_cache;
        cur.freq_bits == next.freq_bits
            && cur.pitch_bits == next.pitch_bits
            && cur.decay_bits == next.decay_bits
            && cur.structure_bits == next.structure_bits
            && cur.brightness_bits == next.brightness_bits
            && cur.damping_bits == next.damping_bits
            && cur.position_bits == next.position_bits
            && cur.stiffness_bits == next.stiffness_bits
            && cur.sample_rate_bits == next.sample_rate_bits
            && cur.channels == next.channels
    }

    fn ensure_channel_capacity_off_rt(&mut self, channels: usize) -> usize {
        #[cfg(feature = "std")]
        let in_rt = crate::safety::is_in_real_time_context();
        #[cfg(not(feature = "std"))]
        let in_rt = false;
        if !in_rt {
            if self.partials.len() < channels {
                self.partials
                    .resize_with(channels, || [PartialResonator::default(); NUM_PARTIALS]);
            }
            if self.dc_x1.len() < channels {
                self.dc_x1.resize(channels, 0.0);
            }
            if self.dc_y1.len() < channels {
                self.dc_y1.resize(channels, 0.0);
            }
        }
        channels
            .min(self.partials.len())
            .min(self.dc_x1.len())
            .min(self.dc_y1.len())
    }

    fn update_partials(&mut self, sample_rate: f32, channels: usize) {
        let active_channels = self.ensure_channel_capacity_off_rt(channels);
        let next_cache = self.current_params_cache(sample_rate, active_channels);
        if self.params_match_cache(&next_cache) {
            return;
        }
        self.params_cache = next_cache;

        let clean_freq =
            sanitize_clamped(self.freq, DEFAULT_FREQ_HZ, MIN_FREQ_HZ, MAX_PARAM_FREQ_HZ);
        let clean_pitch = sanitize_clamped(
            self.pitch_offset,
            0.0,
            -MAX_PITCH_OFFSET_ST,
            MAX_PITCH_OFFSET_ST,
        );
        let clean_decay = sanitize_clamped(self.decay, DEFAULT_DECAY, 0.0, 1.0);
        let clean_damping = sanitize_clamped(self.damping, DEFAULT_DAMPING, 0.0, 1.0);
        let clean_brightness = sanitize_clamped(self.brightness, DEFAULT_BRIGHTNESS, 0.0, 1.0);
        let clean_position = sanitize_clamped(self.position, DEFAULT_POSITION, 0.0, 1.0);
        let clean_stiffness = sanitize_clamped(self.stiffness, 0.0, 0.0, 1.0);
        let s_clamped = sanitize_clamped(self.structure, 0.0, 0.0, 1.0);

        let f0 = (clean_freq * (2.0_f32).fast_powf(clean_pitch * (1.0 / 12.0)))
            .clamp(MIN_FREQ_HZ, sample_rate * 0.45);
        let inv_sr = 1.0 / sample_rate;
        let nyquist_42 = sample_rate * 0.42;
        let inv_nyquist_42 = 1.0 / nyquist_42.max(1.0);
        let decay_base = clean_decay.max(0.05) * (0.4 + clean_damping * 19.2);

        let mut coeffs_left =
            [(0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32); NUM_PARTIALS];
        let mut coeffs_right =
            [(0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32); NUM_PARTIALS];
        let stereo_spread_active = active_channels >= 2;
        let mut active_overtone_idx = 0usize;
        let overtone_exp = if s_clamped <= STRUCTURE_SPLIT {
            1.0 + s_clamped * STRUCTURE_LOW_EXP_SLOPE
        } else {
            STRUCTURE_LOW_EXP_HALF + (s_clamped - STRUCTURE_SPLIT) * STRUCTURE_HIGH_EXP_SLOPE
        };
        for i in 0..NUM_PARTIALS {
            let partial_idx = (i + 1) as f32;

            // Anchor fundamental (`i == 0`) at `1.0 * f0` across all `structure` and `stiffness`
            // values; sweep overtones continuously from harmonic (`1.0`) to bar-like (`2.0`).
            let (ratio, stiffness_shift) = if i == 0 {
                (1.0, 1.0)
            } else {
                let r_overtone = if s_clamped <= 1.0e-6 {
                    partial_idx
                } else {
                    crate::tuning::exp2_exact_f32(overtone_exp * libm::log2f(partial_idx))
                };
                let stiff = 1.0
                    + clean_stiffness
                        * (partial_idx * partial_idx - 1.0)
                        * STIFFNESS_INHARMONIC_COEFF;
                (r_overtone, stiff)
            };
            let f_unclamped = f0 * ratio * stiffness_shift;
            let f = f_unclamped.clamp(MIN_FREQ_HZ, sample_rate * 0.45);
            let w = core::f32::consts::TAU * f * inv_sr;

            let hf_damping_mult = 1.0 / (1.0 + (f * 0.0004) * (f * 0.0004));
            let decay = (decay_base
                * (1.0 - (partial_idx - 1.0) / (NUM_PARTIALS as f32) * (1.0 - clean_brightness))
                * hf_damping_mult)
                .max(0.001);

            let r = libm::expf(-1.0 / (decay * sample_rate)).min(MAX_POLE_RADIUS);

            let position_amp =
                crate::fast_math::fast_sin(partial_idx * core::f32::consts::PI * clean_position)
                    .abs()
                    / partial_idx;

            let hf_ratio = (partial_idx - 1.0) / (NUM_PARTIALS as f32 - 1.0);
            let brightness_tilt = 1.0 - hf_ratio * (1.0 - clean_brightness);
            let nyquist_ratio = f_unclamped * inv_nyquist_42;
            let nyquist_taper = (1.0 - nyquist_ratio * nyquist_ratio).clamp(0.0, 1.0);
            let amp = if f_unclamped >= nyquist_42 {
                0.0
            } else {
                position_amp * brightness_tilt * nyquist_taper
            };

            let (pan_l, pan_r, detune_r, quad_spread) = if !stereo_spread_active {
                (1.0, 1.0, 0.0, 0.0)
            } else if i == 0 {
                (1.0, 1.0, 0.0, STEREO_MODAL_QUAD_SPREAD)
            } else {
                let idx = active_overtone_idx;
                if amp > 1.0e-6 {
                    active_overtone_idx += 1;
                }
                if idx.is_multiple_of(2) {
                    (
                        STEREO_OVERTONE_MAJOR_GAIN,
                        STEREO_OVERTONE_MINOR_GAIN,
                        STEREO_RIGHT_DETUNE_RATIO,
                        0.0,
                    )
                } else {
                    (
                        STEREO_OVERTONE_MINOR_GAIN,
                        STEREO_OVERTONE_MAJOR_GAIN,
                        -STEREO_RIGHT_DETUNE_RATIO,
                        0.0,
                    )
                }
            };

            let (sin_w, cos_w) = crate::fast_math::sincos_exact_f32(w);
            let g_left = if amp > 0.0 {
                (amp * pan_l * OUTPUT_GAIN) / sin_w.abs().max(MIN_MODAL_SIN_W)
            } else {
                0.0
            };
            coeffs_left[i] = (w, r, g_left, -quad_spread * g_left, r * cos_w, r * sin_w);

            if detune_r == 0.0 {
                let g_right = if amp > 0.0 {
                    (amp * pan_r * OUTPUT_GAIN) / sin_w.abs().max(MIN_MODAL_SIN_W)
                } else {
                    0.0
                };
                coeffs_right[i] = (w, r, g_right, quad_spread * g_right, r * cos_w, r * sin_w);
            } else {
                let f_r = (f_unclamped * (1.0 + detune_r)).clamp(20.0, sample_rate * 0.45);
                let w_r = core::f32::consts::TAU * f_r * inv_sr;
                let (sin_wr, cos_wr) = crate::fast_math::sincos_exact_f32(w_r);
                let g_right = if amp > 0.0 {
                    (amp * pan_r * OUTPUT_GAIN) / sin_wr.abs().max(MIN_MODAL_SIN_W)
                } else {
                    0.0
                };
                coeffs_right[i] = (
                    w_r,
                    r,
                    g_right,
                    quad_spread * g_right,
                    r * cos_wr,
                    r * sin_wr,
                );
            }
        }

        for (ch, ch_partials) in self.partials.iter_mut().enumerate().take(active_channels) {
            let src = if ch % 2 == 1 {
                &coeffs_right
            } else {
                &coeffs_left
            };
            for (p, &(w, r, g, g2, c, s)) in ch_partials.iter_mut().zip(src.iter()) {
                p.f = w;
                p.r = r;
                p.g = g;
                p.g2 = g2;
                p.c = c;
                p.s = s;
            }
        }
    }

    /// Only recalculates partials when the frequency has changed significantly
    /// (>1% relative change), avoiding redundant trig/exp operations
    /// per sample during audio-rate modulation.
    fn update_partials_if_changed(&mut self, sample_rate: f32, channels: usize) {
        let active_channels = self.ensure_channel_capacity_off_rt(channels);
        let effective_freq = self.freq * (2.0_f32).fast_powf(self.pitch_offset * (1.0 / 12.0));
        let needs_resize = self.params_cache.channels != active_channels;
        let freq_change = (effective_freq - self.last_update_freq).abs();
        if needs_resize || !effective_freq.is_finite() || freq_change > self.last_update_freq * 0.01
        {
            self.update_partials(sample_rate, active_channels);
            self.last_update_freq = sanitize_finite(effective_freq, DEFAULT_FREQ_HZ);
        }
    }

    #[inline]
    fn next_noise_sample(&mut self) -> f32 {
        self.rand_seed = self
            .rand_seed
            .wrapping_mul(LCG_MULTIPLIER)
            .wrapping_add(LCG_INCREMENT);
        (((self.rand_seed >> 16) & 0x7fff) as f32 * crate::constants::NOISE_SCALE_15BIT - 0.5) * 2.0
    }

    #[inline]
    fn sample_strike_exciter_pair(&mut self) -> [f32; 2] {
        if self.excitation_samples == 0 {
            return [0.0; 2];
        }
        let total = self.excitation_total.max(self.excitation_samples).max(1) as f32;
        let elapsed = (total - self.excitation_samples as f32) / total;
        let decay = (1.0 - elapsed.clamp(0.0, 1.0)).max(0.0);
        let env = decay * decay;
        let pulse_sr_scale = REFERENCE_EXCITATION_SAMPLES / total;
        let noise_sr_scale = libm::sqrtf(pulse_sr_scale);
        let n_mid = self.next_noise_sample();
        let n_side = self.next_noise_sample();
        let vel = self.last_velocity;
        let mid = vel
            * (EXCITER_PULSE_GAIN * env * pulse_sr_scale
                + EXCITER_MID_NOISE_GAIN * n_mid * decay * noise_sr_scale);
        let side = vel * EXCITER_SIDE_NOISE_GAIN * n_side * decay * noise_sr_scale;
        self.excitation_samples = self.excitation_samples.saturating_sub(1);
        [mid + side, mid - side]
    }

    #[inline]
    fn process_channel_sample(
        &mut self,
        ch: usize,
        in_sample: f32,
        strike_exc: f32,
        dc_pole: f32,
    ) -> f32 {
        let x = sanitize_finite(in_sample, 0.0) + sanitize_finite(strike_exc, 0.0);

        let mut y_total = 0.0_f32;
        for p in &mut self.partials[ch] {
            let s1_prev = sanitize_finite(p.s1, 0.0);
            let s2_prev = sanitize_finite(p.s2, 0.0);
            let s1_next = sanitize_finite(p.c * s1_prev - p.s * s2_prev + p.g * x, 0.0);
            let s2_next = sanitize_finite(p.s * s1_prev + p.c * s2_prev + p.g2 * x, 0.0);
            p.s1 = s1_next;
            p.s2 = s2_next;
            y_total += s1_next;
        }
        y_total = sanitize_finite(y_total, 0.0);

        let coupling = sanitize_clamped(self.coupling, 0.0, 0.0, 1.0);
        if coupling > 0.0 {
            let c = coupling * 0.05;
            for j in 0..NUM_PARTIALS - 1 {
                let diff = self.partials[ch][j].s1 - self.partials[ch][j + 1].s1;
                self.partials[ch][j].s1 -= c * diff;
                self.partials[ch][j + 1].s1 += c * diff;
            }
        }

        let dc_x_prev = sanitize_finite(self.dc_x1[ch], 0.0);
        let dc_y_prev = sanitize_finite(self.dc_y1[ch], 0.0);
        let y_clean = sanitize_finite(y_total - dc_x_prev + dc_pole * dc_y_prev, 0.0);
        self.dc_x1[ch] = y_total;
        self.dc_y1[ch] = y_clean;
        y_clean
    }

    pub(crate) fn process(
        &mut self,
        inputs: ResonatorNodeInputs,
        outputs: &mut ResonatorNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        let raw_sr = crate::fast_math::positive_f64_to_f32(context.sample_rate);
        let sample_rate = if raw_sr.is_finite() && raw_sr >= MIN_RESONATOR_SR_HZ {
            raw_sr.min(MAX_RESONATOR_SR_HZ)
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        if !self.freq.is_finite() || self.freq <= 0.0 {
            self.freq = DEFAULT_FREQ_HZ;
        }
        if !self.param_freq.is_finite() || self.param_freq <= 0.0 {
            self.param_freq = DEFAULT_FREQ_HZ;
        }
        self.pitch_offset = sanitize_clamped(
            self.pitch_offset,
            0.0,
            -MAX_PITCH_OFFSET_ST,
            MAX_PITCH_OFFSET_ST,
        );
        self.decay = sanitize_clamped(self.decay, DEFAULT_DECAY, 0.0, 1.0);
        self.last_velocity =
            sanitize_clamped(self.last_velocity, DEFAULT_VELOCITY, MIN_NOTE_VELOCITY, 1.0);

        if inputs.freq.is_constant() {
            let freq_base = inputs.freq.base();
            if freq_base.is_finite() {
                if freq_base >= MIN_FREQ_HZ && (freq_base - self.freq).abs() > 1e-4 {
                    if !self.runtime_freq_dirty {
                        self.param_freq = self.freq;
                        self.runtime_freq_dirty = true;
                    }
                    self.freq = freq_base.min(MAX_PARAM_FREQ_HZ);
                } else if freq_base > 0.0 && freq_base < MIN_FREQ_HZ {
                    if !self.runtime_freq_dirty {
                        self.param_freq = self.freq;
                        self.runtime_freq_dirty = true;
                    }
                    self.freq = (DEFAULT_FREQ_HZ
                        * crate::fast_math::semitone_ratio((freq_base - 0.5) * 24.0))
                    .clamp(MIN_FREQ_HZ, MAX_PARAM_FREQ_HZ);
                }
            }
        }
        self.structure = sanitize_clamped(inputs.structure.base(), 0.0, 0.0, 1.0);
        self.brightness = sanitize_clamped(inputs.brightness.base(), DEFAULT_BRIGHTNESS, 0.0, 1.0);
        self.damping = sanitize_clamped(inputs.damping.base(), DEFAULT_DAMPING, 0.0, 1.0);
        self.position = sanitize_clamped(inputs.position.base(), DEFAULT_POSITION, 0.0, 1.0);
        self.stiffness = sanitize_clamped(inputs.stiffness.base(), 0.0, 0.0, 1.0);
        self.coupling = sanitize_clamped(inputs.coupling.base(), 0.0, 0.0, 1.0);

        if let Some(events) = inputs.midi {
            for &ev in events.as_vec() {
                self.handle_midi_event_impl(ev);
            }
            pool.return_midi_buffer(events);
        }

        let mut block_midi = core::mem::take(&mut self.block_midi_scratch);
        self.partition_pending_midi(frames, &mut block_midi);

        let mut audio_in = inputs.r#in.unwrap_or_zeroed(frames, channels, pool);
        audio_in.sanitize_non_finite();
        if audio_in.gain() == 0.0 && !audio_in.is_silent() {
            audio_in.make_silent();
        }
        audio_in.bake_gain();
        let exciter_silent = audio_in.is_silent()
            || audio_in
                .as_raw()
                .iter()
                .all(|&s| !s.is_finite() || s.abs() <= SILENT_INPUT_EPSILON);

        if !self.is_ringing
            && self.excitation_samples == 0
            && exciter_silent
            && block_midi.is_empty()
        {
            self.block_midi_scratch = block_midi;
            pool.return_audio_buffer(audio_in);
            let silent_out = pool.get_audio_buffer_zeroed(frames, channels);
            outputs.set_out(silent_out, pool);
            return;
        }
        let active_channels = self.ensure_channel_capacity_off_rt(channels);
        if self.is_ringing || self.excitation_samples > 0 || !exciter_silent {
            self.is_ringing = true;
            self.update_partials(sample_rate, active_channels);
            self.last_update_freq = sanitize_finite(
                self.freq * (2.0_f32).fast_powf(self.pitch_offset * (1.0 / 12.0)),
                DEFAULT_FREQ_HZ,
            );
        }

        let mut base_freq = self.freq;
        let mut audio_out = pool.get_audio_buffer_zeroed(frames, channels);
        let proc_frames = frames.min(audio_out.frames());
        let raw_in = audio_in.as_raw();
        let raw_out = audio_out.as_raw_mut();
        let cutoff_buf_opt = inputs.freq.as_option_slice();
        let freq_channels = inputs.freq.channels().max(1);
        let in_channels = audio_in.channels().max(1);
        let dc_pole = libm::expf(-core::f32::consts::TAU * DC_BLOCKER_CUTOFF_HZ / sample_rate);

        for slice in crate::dsp::sub_block_slicer::SubBlockSlicer::new(&block_midi, proc_frames) {
            if !slice.events_at_start.is_empty() {
                self.apply_slice_midi_events(
                    slice.events_at_start,
                    sample_rate,
                    active_channels,
                    &mut base_freq,
                );
            }
            if slice.is_empty()
                || (!self.is_ringing && self.excitation_samples == 0 && exciter_silent)
            {
                continue;
            }
            self.is_ringing = true;
            for i in slice.start_frame..slice.end_frame {
                if let Some(b) = cutoff_buf_opt
                    && let Some(&df) = b.get(i * freq_channels)
                {
                    let modulated = if df.is_finite() {
                        base_freq + df
                    } else {
                        base_freq
                    };
                    self.freq = if modulated.is_finite() {
                        modulated.clamp(MIN_FREQ_HZ, MAX_PARAM_FREQ_HZ)
                    } else {
                        base_freq
                    };
                    self.update_partials_if_changed(sample_rate, active_channels);
                }
                let strike_pair = self.sample_strike_exciter_pair();
                for ch in 0..active_channels {
                    let in_sample = raw_in
                        .get(i * in_channels + (ch % in_channels))
                        .map_or(0.0, |&s| s);
                    raw_out[i * channels + ch] =
                        self.process_channel_sample(ch, in_sample, strike_pair[ch & 1], dc_pole);
                }
            }
        }
        self.freq = base_freq;
        self.block_midi_scratch = block_midi;

        let mut max_state_sq = 0.0_f32;
        for ch_partials in self.partials.iter().take(active_channels) {
            for p in ch_partials {
                let e = p.s1 * p.s1 + p.s2 * p.s2;
                if e > max_state_sq {
                    max_state_sq = e;
                }
            }
        }
        if max_state_sq < RING_ENERGY_SILENCE_SQ && self.excitation_samples == 0 {
            self.is_ringing = false;
            for ch_partials in self.partials.iter_mut().take(active_channels) {
                for p in ch_partials.iter_mut() {
                    p.s1 = 0.0;
                    p.s2 = 0.0;
                }
            }
            self.dc_x1.fill(0.0);
            self.dc_y1.fill(0.0);
        }

        outputs.set_out(audio_out, pool);
        pool.return_audio_buffer(audio_in);
    }
}

#[cfg(test)]
mod tests;
