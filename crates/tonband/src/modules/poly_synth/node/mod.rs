use alloc::{boxed::Box, vec, vec::Vec};

use audio_engine_macros::audio_node;

use super::{
    patch::PolySynthPatch,
    state::{
        ATTACK_RANGE_SECS, DECAY_RANGE_SECS, FILTER_ENV_AMOUNT_DOC, FILTER_ENV_AMOUNT_RANGE,
        GAIN_RANGE, LFO_DEPTH_RANGE, LFO_RATE_RANGE_HZ, PITCH_RANGE, PolySynthState,
        RELEASE_RANGE_SECS, RESONANCE_RANGE,
    },
    voice::PolyVoice,
    voices::{OscillatorVoice, oscillator_voice::render::StereoBusSliceSpec},
};
use crate::{
    events::{MidiEvent, TimedMidiEvent},
    fast_math::FastMathExt,
    graph::{AudioBufferPool, GraphParameterSmoother, ProcessContext},
};

mod output_bus;
#[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
mod simd_voices;

pub(super) const MAX_PENDING_MIDI: usize =
    if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
        64
    } else {
        256
    };
const INITIAL_TEMP_FRAMES: usize = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
    256
} else {
    8192
};
/// Extra pre-allocated voice slots reserved for click-free 10 ms voice-steal crossfades.
pub const STEAL_HEADROOM_VOICES: usize = if cfg!(any(
    target_os = "none",
    all(feature = "embedded-dsp", not(test))
)) {
    2
} else {
    8
};
/// Log2-octave smoothing time constant (`4.5 ms`) for block-rate `cutoff` jumps on active voices.
const CUTOFF_SMOOTHING_MS: f32 = 4.5;
/// `log2(20_000.0 Hz)` initial state for `PolySynthNode::cutoff_smoother`.
const DEFAULT_CUTOFF_OCTAVES: f32 = 14.287_712;
/// Maximum polyphonic voices supported on desktop/host targets.
#[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
pub(super) const MAX_POLY_VOICES: usize = 32;
#[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
pub(super) const MAX_POLY_VOICES: usize = 4;
/// Capacity of the fixed-size stack-allocated monophonic/legato held-note stack.
pub(super) const MONO_NOTE_STACK_CAP: usize = 16;
/// Time constant over which a held chord tone glides to a new stereo slot when keys join or leave.
const CHORD_SCATTER_SMOOTHING_MS: f32 = 25.0;

/// Held key entry in the monophonic/legato trill stack.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MonoHeldNote {
    pub channel: u8,
    pub note: u8,
    pub velocity: f32,
}

#[cfg(test)]
use super::midi_dispatch::*;

/// Polyphonic headroom scaling to prevent multi-voice accumulation clipping.
pub(super) const POLY_HEADROOM_GAIN: f32 = 0.55;
/// First-order output DC blocker high-pass cutoff frequency in Hz (`exp(-TAU * DC_CUTOFF_HZ / sr)`).
pub(super) const DC_CUTOFF_HZ: f32 = 3.8;
/// Maximum residual post-fader DC tail cleared when an idle node receives a fresh `NoteOn`.
const IDLE_DC_RESET_MAX: f32 = 5.0e-3;

/// `PolySynthNode` struct.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "PolySynth",
    doc = "docs/modules/poly_synth.md",
    source,
    manual_state
)]
#[inputs(
    r#in(Midi, required, doc = "MIDI events for synthesis."),
    gain(Control, default = 1.0, min = 0.0, max = 8.0, doc = "Overall synth gain."),
    cutoff(
        Audio, Control, default = 20000.0, min = 20.0, max = 20000.0, unit = "Hz",
        doc = "Filter Cutoff (Hz)"
    ),
    resonance(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Filter Resonance"),
    attack(Control, default = 0.005, min = 0.0001, max = 5.0, doc = "Attack Time (s)"),
    decay(Control, default = 0.2, min = 0.001, max = 30.0, doc = "Decay Time (s)"),
    sustain(Control, default = 0.7, min = 0.0, max = 1.0, doc = "Sustain Level"),
    release(Control, default = 0.25, min = 0.001, max = 10.0, doc = "Release Time (s)"),
    waveform(
        Control, default = 0.0, min = 0.0, max = 25.0, integer,
        labels = [
            "saw", "pulse", "triangle", "sine", "pluck", "pad", "piano", "strings", "tine_piano",
            "upright", "guitar", "vibes", "horns", "sax", "fire", "jump", "place_sand",
            "place_water", "place_fire", "place_wall", "goal", "accordion", "supersaw", "keys",
            "organ", "brass"
        ],
        doc = "Waveform (0=Saw, 1=Pulse, 2=Tri, 3=Sin, 4=Pluck, 5=Pad)"
    ),
    timbre(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Timbre / Brightness"),
    lfo_rate(Control, default = 0.0, min = 0.0, max = 30.0, doc = "LFO Rate in Hz"),
    lfo_depth(Control, default = 0.0, min = 0.0, max = 1.0, doc = "LFO Filter Cutoff Depth"),
    vibrato_rate(Control, default = 0.0, min = 0.0, max = 12.0, doc = "Per-note pitch vibrato rate (Hz)"),
    vibrato_depth(Control, default = 0.0, min = 0.0, max = 2.0, doc = "Pitch vibrato depth (semitones)"),
    vibrato_delay(Control, default = 0.0, min = 0.0, max = 4.0, doc = "Vibrato fade-in time after note onset (s)"),
    decay_keytrack(
        Control, default = 0.0, min = 0.0, max = 2.0,
        doc = "Amp decay keyboard tracking: decay time scales by (f / C4)^-k"
    ),
    mpe_p_gain(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Pressure to gain"),
    mpe_bend(Control, default = 48.0, min = 0.0, max = 96.0, doc = "MPE bend range"),
    pitch(Control, default = 1.0, min = 0.0001, max = 16.0, doc = "Pitch scale factor (1.0 = normal)"),
    pan(Control, default = 0.0, min = -1.0, max = 1.0, doc = "Track stereo position (-1 = left, 1 = right)"),
    pitch_drift(
        Control, default = 1.0, min = 0.0, max = 1.0,
        doc = "Physical-model pitch tension/scoop drift depth (0.0 = off, 1.0 = default)"
    )
)]
#[outputs(out(Audio, required, doc = "Stereo synth output."))]
pub struct PolySynthNode {
    pub state: PolySynthState,
    pub gain: f32,
    pub pitch: f32,
    pub lfo_rate: f32,
    pub lfo_depth: f32,
    pub lfo_phase: f32,
    pub tremolo_phase: f32,
    pub mpe_p_gain: f32,
    pub mpe_bend: f32,
    pub gain_smoother: crate::graph::GraphParameterSmoother,
    /// Smooths track pan changes (per-step pan locks) so position jumps never click.
    pub pan_smoother: crate::graph::GraphParameterSmoother,
    /// Smooths block-rate `cutoff` control jumps in log2-octave space while voices are active.
    pub cutoff_smoother: crate::graph::GraphParameterSmoother,
    /// Per-voice smoothed chord slot (see `chord_rank_scatter`).
    pub voice_scatter: Vec<crate::graph::GraphParameterSmoother>,
    /// Voices that started a note since the last slot update.
    pub voice_scatter_snap: Vec<bool>,
    /// Scratch `(note, voice index)` list of the held keys, sorted to rank the chord tones.
    pub(super) held_notes_scratch: Vec<(u8, usize)>,
    /// Fixed-size stack-allocated held-note stack for monophonic/legato trills.
    pub mono_note_stack: [MonoHeldNote; MONO_NOTE_STACK_CAP],
    /// Number of valid entries in `mono_note_stack`.
    pub mono_note_stack_len: usize,
    pub voices: Vec<Option<PolyVoice>>,
    pub voice_to_note: Vec<Option<(u8, u8)>>,
    pub voice_to_channel: Vec<u8>,
    pub voice_to_timing: Vec<u32>,
    pub pending_midi: Vec<TimedMidiEvent>,
    pub pending_midi_len: usize,
    /// Pre-allocated heap scratch for sorting MIDI events in `process()`.
    pub(super) midi_events_scratch: Box<crate::dsp::sub_block_slicer::SortedMidiEvents>,
    pub max_voices: usize,
    pub sample_rate: f32,
    pub temp_buffer: Vec<f32>,
    /// Running absolute sample counter for correct phase computation across buffers.
    pub abs_sample_counter: i64,
    /// Running deterministic note-trigger index for per-voice `slop` tolerance seeding.
    pub note_trigger_counter: u64,
    pub woke_by_message: bool,
    pub voice_limit_toast_pending: bool,
    /// DC blocker previous input state per channel (`x[n-1]`).
    pub dc_x: [f32; 2],
    /// DC blocker previous output state per channel (`y[n-1]`).
    pub dc_y: [f32; 2],
    /// 2-pole analog DAC reconstruction filter state per channel (`[stage0, stage1]`).
    pub lp_out: [[f32; 2]; 2],
    /// Pre-boxed idle [`PolyVoice::Oscillator`] slots recycled during `NoteOn` so replacing a
    /// `None`, `Sample`, or `Loading` voice slot never calls `Box::new` on the audio thread.
    pub(super) spare_osc_pool: Vec<PolyVoice>,
    /// Deferred off-RT retirement buffer holding displaced `Sample`/`Loading` voices so their
    /// `Arc<Vec<f32>>` payloads are never dropped on the real-time audio thread.
    pub(super) retired_voices: Vec<PolyVoice>,
}

impl PolySynthNode {
    #[must_use]
    pub(super) fn make_idle_poly_voice(sample_rate: f32) -> PolyVoice {
        let mut osc = OscillatorVoice::new(PolySynthPatch::Pulse, 440.0, 0.0, sample_rate);
        osc.envelope.state = crate::dsp::envelope::EnvelopeState::Idle;
        osc.envelope.current_level = 0.0;
        osc.amp_curve_envelope.stage = crate::dsp::envelope_dahdsr::DahdsrStage::Idle;
        osc.amp_curve_envelope.current_level = 0.0;
        osc.filter_envelope.stage = crate::dsp::envelope_dahdsr::DahdsrStage::Idle;
        osc.filter_envelope.current_level = 0.0;
        osc.pitch_envelope.state = crate::dsp::envelope::EnvelopeState::Idle;
        osc.pitch_envelope.current_level = 0.0;
        PolyVoice::from_oscillator(osc)
    }

    pub(super) fn reserve_voice_pool_slots(&mut self, max_capacity_voices: usize) {
        let clamped = max_capacity_voices.clamp(1, MAX_POLY_VOICES);
        let needed_pool = clamped + STEAL_HEADROOM_VOICES;
        if self.voices.len() < needed_pool {
            let sr = self.sample_rate.max(1.0);
            self.voices
                .resize_with(needed_pool, || Some(Self::make_idle_poly_voice(sr)));
            self.voice_to_note.resize(needed_pool, None);
            self.voice_to_channel.resize(needed_pool, 0);
            self.voice_to_timing.resize(needed_pool, 0);
            self.voice_scatter.resize_with(needed_pool, || {
                let mut sm = crate::graph::GraphParameterSmoother::with_time_ms(
                    0.0,
                    CHORD_SCATTER_SMOOTHING_MS,
                );
                sm.set_sample_rate(sr);
                sm
            });
            self.voice_scatter_snap.resize(needed_pool, false);
        }
        if self.held_notes_scratch.capacity() < clamped {
            self.held_notes_scratch
                .reserve(clamped - self.held_notes_scratch.len());
        }
        let sr = self.sample_rate.max(1.0);
        if self.spare_osc_pool.len() < needed_pool {
            self.spare_osc_pool
                .resize_with(needed_pool, || Self::make_idle_poly_voice(sr));
        }
        if self.retired_voices.capacity() < needed_pool {
            self.retired_voices
                .reserve(needed_pool - self.retired_voices.len());
        }
    }

    pub(super) fn ensure_voice_pool_capacity(&mut self, max_voices: usize) {
        let clamped = max_voices.clamp(1, MAX_POLY_VOICES);
        self.reserve_voice_pool_slots(clamped);
        self.max_voices = clamped;
    }

    #[must_use]
    pub fn new(max_voices: usize) -> Self {
        let max_voices = max_voices.clamp(1, MAX_POLY_VOICES);
        let pool_size = max_voices + STEAL_HEADROOM_VOICES;
        let mut state = PolySynthState::default();
        state.max_voices = max_voices;
        state.channel_map[..16].fill(Some(PolySynthPatch::Saw));
        Self {
            state,
            gain: 1.0,
            pitch: 1.0,
            lfo_rate: 0.0,
            lfo_depth: 0.0,
            lfo_phase: 0.0,
            tremolo_phase: 0.0,
            gain_smoother: crate::graph::GraphParameterSmoother::new(1.0),
            pan_smoother: crate::graph::GraphParameterSmoother::new(0.0),
            cutoff_smoother: crate::graph::GraphParameterSmoother::with_time_ms(
                DEFAULT_CUTOFF_OCTAVES,
                CUTOFF_SMOOTHING_MS,
            ),
            voice_scatter: vec![
                crate::graph::GraphParameterSmoother::with_time_ms(
                    0.0,
                    CHORD_SCATTER_SMOOTHING_MS,
                );
                pool_size
            ],
            voice_scatter_snap: vec![false; pool_size],
            held_notes_scratch: Vec::with_capacity(max_voices),
            mono_note_stack: [MonoHeldNote::default(); MONO_NOTE_STACK_CAP],
            mono_note_stack_len: 0,
            voices: (0..pool_size)
                .map(|_| {
                    Some(Self::make_idle_poly_voice(
                        crate::constants::DEFAULT_SAMPLE_RATE,
                    ))
                })
                .collect(),
            voice_to_note: vec![None; pool_size],
            voice_to_channel: vec![0; pool_size],
            voice_to_timing: vec![0; pool_size],
            pending_midi: vec![
                TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel: 0,
                        note: 0,
                        velocity: 0.0,
                    }
                };
                MAX_PENDING_MIDI
            ],
            pending_midi_len: 0,
            midi_events_scratch: Box::default(),
            max_voices,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            temp_buffer: vec![0.0; INITIAL_TEMP_FRAMES * 2],
            abs_sample_counter: 0,
            note_trigger_counter: 0,
            cutoff: 20000.0,
            resonance: 0.0,
            attack: 0.005,
            decay: 0.2,
            sustain: 0.7,
            release: 0.25,
            waveform: 0.0,
            timbre: 0.0,
            vibrato_rate: 0.0,
            vibrato_depth: 0.0,
            vibrato_delay: 0.0,
            decay_keytrack: 0.0,
            pitch_drift: 1.0,
            mpe_p_gain: 0.0,
            mpe_bend: 48.0,
            pan: 0.0,
            woke_by_message: false,
            voice_limit_toast_pending: false,
            dc_x: [0.0; 2],
            dc_y: [0.0; 2],
            lp_out: [[0.0; 2]; 2],
            spare_osc_pool: (0..pool_size)
                .map(|_| Self::make_idle_poly_voice(crate::constants::DEFAULT_SAMPLE_RATE))
                .collect(),
            retired_voices: Vec::with_capacity(pool_size),
        }
    }

    pub fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        if self.voice_limit_toast_pending {
            self.voice_limit_toast_pending = false;
            Some(crate::status::StatusUpdate::RuntimeError(
                alloc::string::String::from("Voice limit reached"),
            ))
        } else {
            None
        }
    }

    pub fn activate_impl(&mut self, sample_rate: f64, max_frames: usize) {
        let sr = crate::fast_math::f64_to_f32_soft_free(sample_rate);
        if sr > 0.0 && sr.is_finite() {
            let old_sr = self.sample_rate;
            if old_sr > 0.0 && old_sr.is_finite() && (sr - old_sr).abs() > 0.5 {
                for slot in &mut self.voices {
                    if let Some(PolyVoice::Oscillator(osc)) = slot {
                        osc.rescale_sample_rate(old_sr, sr);
                    }
                }
            }
            self.sample_rate = sr;
        }
        // Flush any displaced Sample/Loading voices off the real-time audio thread.
        self.retired_voices.clear();
        #[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
        self.reserve_voice_pool_slots(MAX_POLY_VOICES);
        #[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
        self.reserve_voice_pool_slots(self.state.max_voices);
        let min_frames = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
            256
        } else {
            512
        };
        self.temp_buffer.resize(max_frames.max(min_frames) * 2, 0.0);
    }

    #[must_use]
    pub fn active_voices_impl(&self) -> u32 {
        let live = self
            .voices
            .iter()
            .filter(|v| {
                v.as_ref()
                    .is_some_and(|voice| !voice.is_finished() && !voice.is_fast_releasing())
            })
            .count() as u32;
        live.max(u32::from(self.woke_by_message))
    }

    /// Returns the total number of currently sounding synthesis slots, including stolen voices
    /// actively crossfading out inside the `+STEAL_HEADROOM_VOICES` fast-release headroom pool.
    #[must_use]
    pub fn sounding_voices_count(&self) -> u32 {
        self.voices
            .iter()
            .filter(|v| v.as_ref().is_some_and(|voice| !voice.is_finished()))
            .count() as u32
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        use crate::data_model::NodeState;
        self.state.gain = self.gain;
        self.state.cutoff = self.cutoff;
        self.state.resonance = self.resonance;
        self.state.attack = self.attack;
        self.state.decay = self.decay;
        self.state.sustain = self.sustain;
        self.state.release = self.release;
        self.state.timbre = self.timbre;
        self.state.lfo_rate = self.lfo_rate;
        self.state.lfo_depth = self.lfo_depth;
        self.state.vibrato_rate = self.vibrato_rate;
        self.state.vibrato_depth = self.vibrato_depth;
        self.state.vibrato_delay = self.vibrato_delay;
        self.state.decay_keytrack = self.decay_keytrack;
        self.state.pitch_drift = self.pitch_drift;
        self.state.pitch = self.pitch;
        self.state.mod_pressure_to_gain = self.mpe_p_gain;
        self.state.mpe_bend_range = self.mpe_bend;
        self.state.pan = self.pan;
        self.state.set_parameter(name, value);
        if matches!(name, "waveform" | "poly_waveform" | "patch" | "wave")
            && let Some(patch) = self.state.channel_map[0]
        {
            for slot in self.state.channel_map.iter_mut().take(16) {
                *slot = Some(patch);
            }
        }
        self.sync_fields_from_state();
    }

    pub(super) fn sync_fields_from_state(&mut self) {
        if let Some(p) = self.state.channel_map[0] {
            self.waveform = p.to_f32();
        }
        self.gain = self.state.gain;
        self.cutoff = self.state.cutoff;
        self.resonance = self.state.resonance;
        self.attack = self.state.attack;
        self.decay = self.state.decay;
        self.sustain = self.state.sustain;
        self.release = self.state.release;
        self.timbre = self.state.timbre;
        self.lfo_rate = self.state.lfo_rate;
        self.lfo_depth = self.state.lfo_depth;
        self.vibrato_rate = self.state.vibrato_rate;
        self.vibrato_depth = self.state.vibrato_depth;
        self.vibrato_delay = self.state.vibrato_delay;
        self.decay_keytrack = self.state.decay_keytrack;
        self.pitch_drift = self.state.pitch_drift;
        self.pitch = self.state.pitch;
        self.mpe_p_gain = self.state.mod_pressure_to_gain;
        self.mpe_bend = self.state.mpe_bend_range;
        self.pan = self.state.pan;
        self.ensure_voice_pool_capacity(self.state.max_voices);
        for voice in self.voices.iter_mut().flatten() {
            voice.update_params(&self.state);
        }
    }

    #[must_use]
    pub fn extra_parameters_impl(&self) -> Vec<crate::graph::ParameterDefinition> {
        use crate::graph::ParameterDefinition;
        let labels =
            "svf_lp svf_hp svf_bp svf_notch ladder_2p ladder_4p sallen_key_lp sallen_key_hp diode_lp"
                .split_whitespace()
                .map(alloc::string::String::from)
                .collect();
        vec![
            ParameterDefinition::new_enum("filter_type", "Filter Type", labels, 0),
            ParameterDefinition::new(
                "filter_env_amount",
                "Filter Env Amount",
                FILTER_ENV_AMOUNT_RANGE.min,
                FILTER_ENV_AMOUNT_RANGE.max,
                0.0,
            )
            .with_doc(FILTER_ENV_AMOUNT_DOC),
            ParameterDefinition::new("hold", "Hold", 0.0, 10.0, 0.0).with_unit("s"),
            ParameterDefinition::new("filter_attack", "Filter Attack", 0.0001, 10.0, 0.01)
                .with_unit("s"),
            ParameterDefinition::new("filter_hold", "Filter Hold", 0.0, 10.0, 0.0).with_unit("s"),
            ParameterDefinition::new("filter_decay", "Filter Decay", 0.001, 10.0, 0.1)
                .with_unit("s"),
            ParameterDefinition::new("filter_sustain", "Filter Sustain", 0.0, 1.0, 0.8),
            ParameterDefinition::new("filter_release", "Filter Release", 0.001, 10.0, 0.2)
                .with_unit("s"),
            ParameterDefinition::new("filter_keytrack", "Filter Keytrack", 0.0, 1.0, 0.5),
            ParameterDefinition::new("attack_curve", "Attack Curve", -1.0, 1.0, 0.0),
            ParameterDefinition::new("decay_curve", "Decay Curve", -1.0, 1.0, -0.5),
            ParameterDefinition::new("release_curve", "Release Curve", -1.0, 1.0, -0.5),
            ParameterDefinition::new("vel_to_amp", "Vel to Amp", 0.0, 1.0, 0.7),
            ParameterDefinition::new("vel_to_cutoff", "Vel to Cutoff", -60.0, 60.0, 0.0)
                .with_unit("st"),
            ParameterDefinition::new("vel_to_filter_env", "Vel to Filter Env", -1.0, 1.0, 0.0),
            ParameterDefinition::new("vel_to_attack", "Vel to Attack", -1.0, 1.0, 0.0),
            ParameterDefinition::new("vel_curve", "Velocity Curve", -1.0, 1.0, 0.0),
            ParameterDefinition::new("unison", "Unison", 0.0, 1.0, 0.0),
            ParameterDefinition::new("spread", "Stereo Spread", 0.0, 1.0, 1.0),
            ParameterDefinition::new("detune", "Detune", -24.0, 24.0, 0.0).with_unit("st"),
            ParameterDefinition::new("osc_mix", "Osc Mix", 0.0, 1.0, 0.0),
            ParameterDefinition::new_int("voices", "Voices", 1.0, 32.0, 16.0),
            ParameterDefinition::new("glide", "Glide", 0.0, 1.0, 0.0),
            ParameterDefinition::new("tremolo_rate", "Tremolo Rate", 0.0, 30.0, 4.0)
                .with_unit("Hz"),
            ParameterDefinition::new("tremolo_depth", "Tremolo Depth", 0.0, 1.0, 0.0),
            ParameterDefinition::new("slop", "Analog Slop", 0.0, 1.0, 0.0),
            ParameterDefinition::new("osc_sync", "Oscillator Sync", 0.0, 1.0, 0.0),
            ParameterDefinition::new("fm_amount", "FM Cross-Mod Amount", 0.0, 1.0, 0.0),
            ParameterDefinition::new_enum(
                "unison_mode",
                "Unison Mode",
                vec![
                    alloc::string::String::from("vintage"),
                    alloc::string::String::from("supersaw"),
                ],
                0,
            ),
        ]
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        use crate::data_model::NodeState;
        self.state.get_parameter(name)
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    #[must_use]
    pub fn tail_samples_impl(&self) -> u32 {
        let has_sounding_voice = self.woke_by_message
            || self
                .voices
                .iter()
                .any(|v| v.as_ref().is_some_and(|voice| !voice.is_finished()));
        if has_sounding_voice {
            (self.sample_rate * 2.0) as u32
        } else {
            0
        }
    }

    pub fn reset_impl(&mut self) {
        for voice in &mut self.voices {
            Self::silence_voice_in_place(voice);
        }
        self.voice_to_note.fill(None);
        self.voice_to_channel.fill(0);
        self.voice_to_timing.fill(0);
        self.mono_note_stack_len = 0;
        self.pending_midi_len = 0;
        self.midi_events_scratch.clear();
        self.abs_sample_counter = 0;
        self.note_trigger_counter = 0;
        self.lfo_phase = 0.0;
        self.tremolo_phase = 0.0;
        self.gain_smoother.reset(self.gain);
        self.pan_smoother.reset(self.pan);
        self.cutoff_smoother.reset(
            self.cutoff
                .clamp(
                    crate::constants::MIN_CUTOFF_HZ,
                    crate::constants::MAX_CUTOFF_HZ,
                )
                .fast_log2(),
        );
        for smoother in &mut self.voice_scatter {
            smoother.reset(0.0);
        }
        self.voice_scatter_snap.fill(false);
        self.woke_by_message = false;
        self.dc_x = [0.0; 2];
        self.dc_y = [0.0; 2];
        self.lp_out = [[0.0; 2]; 2];
    }

    fn prepare_cutoff_modulation_slice(
        &mut self,
        start: usize,
        sub_len: usize,
        in_cutoff: f32,
        base_clamped: f32,
        mod_slice: Option<&[f32]>,
    ) -> (bool, f32) {
        let has_lfo = self.lfo_depth > 0.001 && self.lfo_rate > 0.001;
        let cutoff_smoothing = mod_slice.is_none() && !self.cutoff_smoother.is_settled();
        let has_cutoff_mod = mod_slice.is_some() || has_lfo || cutoff_smoothing;
        if !has_cutoff_mod {
            return (false, base_clamped);
        }
        let inv_sr = self.sample_rate.recip();
        let eval_cable = |frame_idx: usize| -> f32 {
            let Some(mod_buf) = mod_slice else {
                return base_clamped;
            };
            let mod_val = mod_buf
                .get(frame_idx)
                .or_else(|| mod_buf.first())
                .copied()
                .unwrap_or(0.0);
            if mod_val.abs() <= 1.05 {
                (in_cutoff.max(20.0) * (mod_val * 3.0).fast_exp2()).clamp(
                    crate::constants::MIN_CUTOFF_HZ,
                    crate::constants::MAX_CUTOFF_HZ,
                )
            } else {
                mod_val.clamp(
                    crate::constants::MIN_CUTOFF_HZ,
                    crate::constants::MAX_CUTOFF_HZ,
                )
            }
        };

        let mut last_modulated_cutoff = base_clamped;
        if sub_len > 0 && sub_len * 2 <= self.temp_buffer.len() {
            let inv_base = 1.0 / base_clamped.max(20.0);
            let cutoff_mod_buf = &mut self.temp_buffer[sub_len..sub_len * 2];
            for (k, slot) in cutoff_mod_buf.iter_mut().enumerate() {
                let mod_cutoff = if mod_slice.is_some() {
                    let c = eval_cable(start + k);
                    self.cutoff_smoother.reset(c.fast_log2());
                    c
                } else if cutoff_smoothing {
                    self.cutoff_smoother.next_value().fast_exp2().clamp(
                        crate::constants::MIN_CUTOFF_HZ,
                        crate::constants::MAX_CUTOFF_HZ,
                    )
                } else {
                    base_clamped
                };
                let eff_cutoff = if has_lfo {
                    let lfo_val =
                        crate::fast_math::fast_sin(self.lfo_phase * core::f32::consts::TAU);
                    self.lfo_phase += self.lfo_rate * inv_sr;
                    if self.lfo_phase >= 1.0 {
                        self.lfo_phase -= self.lfo_phase.fast_floor();
                    }
                    (mod_cutoff.max(20.0) * (lfo_val * self.lfo_depth * 2.5).fast_exp2()).clamp(
                        crate::constants::MIN_CUTOFF_HZ,
                        crate::constants::MAX_CUTOFF_HZ,
                    )
                } else {
                    mod_cutoff
                };
                *slot = eff_cutoff * inv_base;
                last_modulated_cutoff = eff_cutoff;
            }
        } else {
            let mod_cutoff = if mod_slice.is_some() {
                eval_cable(start)
            } else {
                self.cutoff_smoother.current().fast_exp2().clamp(
                    crate::constants::MIN_CUTOFF_HZ,
                    crate::constants::MAX_CUTOFF_HZ,
                )
            };
            last_modulated_cutoff = if has_lfo {
                let lfo_val = crate::fast_math::fast_sin(self.lfo_phase * core::f32::consts::TAU);
                (mod_cutoff.max(20.0) * (lfo_val * self.lfo_depth * 2.5).fast_exp2()).clamp(
                    crate::constants::MIN_CUTOFF_HZ,
                    crate::constants::MAX_CUTOFF_HZ,
                )
            } else {
                mod_cutoff
            };
        }
        (true, last_modulated_cutoff)
    }

    fn mix_single_voice_in_slice(
        voice: &mut PolyVoice,
        scatter: &mut GraphParameterSmoother,
        temp_buffer: &mut [f32],
        (start, sub_len, channels, has_cutoff_mod): (usize, usize, usize, bool),
        sub_abs_sample: i64,
        out_raw: &mut [f32],
        context: &ProcessContext<'_>,
    ) {
        let (temp_slice, rest_buf) = temp_buffer.split_at_mut(sub_len);
        let cutoff_mod_opt = if has_cutoff_mod {
            Some(&rest_buf[..sub_len])
        } else {
            None
        };

        if channels == 2
            && let PolyVoice::Oscillator(osc) = voice
            && osc.uses_true_stereo_unison()
        {
            let out_slice = &mut out_raw[start * 2..(start + sub_len) * 2];
            osc.process_stereo_into_bus(
                out_slice,
                StereoBusSliceSpec {
                    sub_len,
                    current_abs_sample: sub_abs_sample,
                    frame_offset: start,
                    cutoff_mod_slice: cutoff_mod_opt,
                    headroom_gain: POLY_HEADROOM_GAIN,
                },
                context,
                scatter,
            );
            return;
        }

        voice.process_with_cutoff_mod(temp_slice, sub_abs_sample, context, start, cutoff_mod_opt);
        if channels == 2 {
            let out_slice = &mut out_raw[start * 2..(start + sub_len) * 2];
            if scatter.is_settled() {
                let (pan_l, pan_r) = crate::graph::buffers::audio_buffer::stereo_balance_gains(
                    scatter.current_value,
                );
                crate::dsp::simd::mix_accumulate_mono_to_stereo(
                    out_slice,
                    temp_slice,
                    pan_l * POLY_HEADROOM_GAIN,
                    pan_r * POLY_HEADROOM_GAIN,
                );
            } else {
                for (f, &mono) in temp_slice.iter().enumerate() {
                    let (pan_l, pan_r) = crate::graph::buffers::audio_buffer::stereo_balance_gains(
                        scatter.next_value(),
                    );
                    let s = mono * POLY_HEADROOM_GAIN;
                    out_slice[f * 2] += s * pan_l;
                    out_slice[f * 2 + 1] += s * pan_r;
                }
            }
        } else {
            crate::dsp::simd::mix_accumulate(
                &mut out_raw[start..start + sub_len],
                temp_slice,
                POLY_HEADROOM_GAIN,
            );
        }
    }

    fn render_active_voices_in_slice(
        &mut self,
        (start, sub_len, channels, has_cutoff_mod, is_emergency): (usize, usize, usize, bool, bool),
        sub_abs_sample: i64,
        out_raw: &mut [f32],
        context: &ProcessContext<'_>,
    ) -> bool {
        let max_emergency_voices = (self.max_voices / 4).clamp(1, 4);
        self.update_chord_scatter_targets();
        let mut any_voice_rendered = false;

        #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
        let lockstep_handled = if !is_emergency && sub_len * 2 <= self.temp_buffer.len() {
            let cutoff_mod_opt = if has_cutoff_mod {
                Some(&self.temp_buffer[sub_len..sub_len * 2])
            } else {
                None
            };
            let (handled, rendered) = Self::try_render_lockstep_filter_voices(
                &mut self.voices,
                &mut self.voice_scatter,
                self.state.filter_type,
                out_raw,
                simd_voices::SliceRenderSpec {
                    start,
                    sub_len,
                    sub_abs_sample,
                    channels,
                    cutoff_mod_opt,
                },
                context,
            );
            if rendered {
                any_voice_rendered = true;
            }
            handled
        } else {
            [false; MAX_POLY_VOICES + STEAL_HEADROOM_VOICES]
        };

        let mut voice_count = 0usize;
        for i in 0..self.voices.len() {
            #[cfg(all(feature = "simd", not(feature = "embedded-dsp")))]
            if lockstep_handled.get(i) == Some(&true) {
                continue;
            }
            if self.voices[i]
                .as_ref()
                .is_none_or(super::voice::PolyVoice::is_finished)
            {
                continue;
            }
            if is_emergency
                && voice_count >= max_emergency_voices
                && let Some(voice) = &mut self.voices[i]
                && !voice.is_fast_releasing()
            {
                voice.trigger_release_fast();
            }
            let Some(voice) = &mut self.voices[i] else {
                continue;
            };
            let count_voice = !voice.is_fast_releasing();
            if sub_len * 2 > self.temp_buffer.len() {
                continue;
            }
            Self::mix_single_voice_in_slice(
                voice,
                &mut self.voice_scatter[i],
                &mut self.temp_buffer,
                (start, sub_len, channels, has_cutoff_mod),
                sub_abs_sample,
                out_raw,
                context,
            );
            if count_voice {
                voice_count += 1;
            }
            any_voice_rendered = true;
        }
        any_voice_rendered
    }

    const fn sync_input_controls_and_smoothers(
        &mut self,
        inputs: &PolySynthNodeInputs,
        snap_idle: bool,
    ) {
        self.state.pitch = inputs.pitch.limited_to(PITCH_RANGE).base();
        self.gain = inputs.gain.limited_to(GAIN_RANGE).base();
        self.state.gain = self.gain;
        if snap_idle {
            self.gain_smoother.reset(self.gain);
        } else {
            self.gain_smoother.set_target(self.gain);
        }
        self.state.mod_pressure_to_gain = inputs.mpe_p_gain.base();
        self.state.mpe_bend_range = inputs.mpe_bend.base();
        self.state.resonance = inputs.resonance.limited_to(RESONANCE_RANGE).base();
        self.state.attack = inputs.attack.limited_to(ATTACK_RANGE_SECS).base();
        self.state.decay = inputs.decay.limited_to(DECAY_RANGE_SECS).base();
        self.state.sustain = inputs.sustain.base();
        self.state.release = inputs.release.limited_to(RELEASE_RANGE_SECS).base();
        self.state.timbre = inputs.timbre.base();
        self.lfo_rate = inputs.lfo_rate.limited_to(LFO_RATE_RANGE_HZ).base();
        self.lfo_depth = inputs.lfo_depth.limited_to(LFO_DEPTH_RANGE).base();
        self.state.vibrato_rate = inputs.vibrato_rate.base();
        self.state.vibrato_depth = inputs.vibrato_depth.base();
        self.state.vibrato_delay = inputs.vibrato_delay.base();
        self.state.decay_keytrack = inputs.decay_keytrack.base();
        self.state.pitch_drift = inputs.pitch_drift.base().clamp(0.0, 1.0);
        self.pan = inputs.pan.base().clamp(-1.0, 1.0);
        self.state.pan = self.pan;
        if snap_idle {
            self.pan_smoother.reset(self.pan);
        } else {
            self.pan_smoother.set_target(self.pan);
        }
    }

    fn prepare_midi_and_waveform_for_block(
        &mut self,
        inputs: &PolySynthNodeInputs,
        frames: usize,
        snap_idle_smoothers: bool,
    ) -> f32 {
        let input_midi_events = inputs.r#in.as_ref().map_or(&[][..], |m| m.as_vec());
        self.midi_events_scratch.populate_from_two_slices(
            &self.pending_midi[..self.pending_midi_len],
            input_midi_events,
            frames,
        );
        self.pending_midi_len = 0;
        if snap_idle_smoothers
            && self.dc_y.iter().all(|y| y.abs() < IDLE_DC_RESET_MAX)
            && self
                .midi_events_scratch
                .as_slice()
                .iter()
                .any(|e| matches!(e.event, MidiEvent::NoteOn { velocity, .. } if velocity > 0.0))
        {
            self.dc_x = [0.0; 2];
            self.dc_y = [0.0; 2];
            self.lp_out = [[0.0; 2]; 2];
        }

        let waveform_base = inputs.waveform.base();
        if (waveform_base - self.waveform).abs() > 1e-5 {
            self.waveform = waveform_base;
            if let Some(patch) = PolySynthPatch::from_f32(waveform_base) {
                self.state.promote_supersaw_default_unison(patch);
                for slot in self.state.channel_map.iter_mut().take(16) {
                    *slot = Some(patch);
                }
            }
        } else if let Some(patch) = PolySynthPatch::from_f32(waveform_base) {
            self.state.channel_map[0] = Some(patch);
            self.state.promote_supersaw_default_unison(patch);
        }
        waveform_base
    }

    fn dispatch_slice_midi_events(
        &mut self,
        event_start: usize,
        event_end: usize,
        waveform_base: f32,
    ) {
        for pass in 0..2 {
            for ev_idx in event_start..event_end {
                let timed_event = self.midi_events_scratch.as_slice()[ev_idx];
                let is_portamento = matches!(
                    timed_event.event,
                    MidiEvent::ControlChange {
                        controller: 5 | 65,
                        ..
                    }
                );
                if (pass == 0) == is_portamento {
                    self.dispatch_midi_event(timed_event, waveform_base);
                }
            }
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: PolySynthNodeInputs,
        outputs: &mut PolySynthNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        self.woke_by_message = false;
        self.sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);
        self.ensure_voice_pool_capacity(self.state.max_voices);
        self.gain_smoother.set_sample_rate(self.sample_rate);
        self.pan_smoother.set_sample_rate(self.sample_rate);
        self.cutoff_smoother.set_sample_rate(self.sample_rate);
        for smoother in &mut self.voice_scatter {
            smoother.set_sample_rate(self.sample_rate);
        }

        let snap_idle_smoothers = self.is_silent_for_smoother_snap();
        self.sync_input_controls_and_smoothers(&inputs, snap_idle_smoothers);

        let channels = context.channels.min(2);
        let mut out_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let out_raw = out_buf.as_raw_mut();

        let mod_slice = inputs.cutoff.as_option_slice();
        if inputs.cutoff.is_constant() {
            self.cutoff = inputs.cutoff.base().clamp(
                crate::constants::MIN_CUTOFF_HZ,
                crate::constants::MAX_CUTOFF_HZ,
            );
            let target_oct = self.cutoff.fast_log2();
            if snap_idle_smoothers {
                self.cutoff_smoother.reset(target_oct);
            } else {
                self.cutoff_smoother.set_target(target_oct);
            }
        }
        let in_cutoff = self.cutoff;
        self.state.cutoff = in_cutoff;
        let waveform_base =
            self.prepare_midi_and_waveform_for_block(&inputs, frames, snap_idle_smoothers);

        let is_emergency = context.budget_exceeded();
        let mut any_voice_rendered = false;
        let base_clamped = in_cutoff.clamp(
            crate::constants::MIN_CUTOFF_HZ,
            crate::constants::MAX_CUTOFF_HZ,
        );
        let (mut slice_frame, mut slice_event_cursor) = (0usize, 0usize);
        while let Some(slice) = self.midi_events_scratch.next_slice_range(
            frames,
            &mut slice_frame,
            &mut slice_event_cursor,
        ) {
            let (start, sub_len) = (slice.start_frame, slice.len());
            let (has_cutoff_mod, last_modulated_cutoff) = self.prepare_cutoff_modulation_slice(
                start,
                sub_len,
                in_cutoff,
                base_clamped,
                mod_slice,
            );
            self.state.cutoff = base_clamped;
            self.dispatch_slice_midi_events(slice.event_start, slice.event_end, waveform_base);

            if sub_len == 0 {
                self.state.cutoff = last_modulated_cutoff;
                continue;
            }
            for voice in self.voices.iter_mut().flatten() {
                if !voice.is_finished() {
                    voice.update_params(&self.state);
                }
            }
            self.state.cutoff = last_modulated_cutoff;
            let sub_abs_sample = self.abs_sample_counter + (start as i64);
            if self.render_active_voices_in_slice(
                (start, sub_len, channels, has_cutoff_mod, is_emergency),
                sub_abs_sample,
                out_raw,
                context,
            ) {
                any_voice_rendered = true;
            }
        }

        self.finalize_poly_output_bus(out_raw, frames, channels, any_voice_rendered);
        self.abs_sample_counter += frames as i64;
        if let Some(midi_buf) = inputs.r#in {
            pool.return_midi_buffer(midi_buf);
        }
        outputs.set_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod idle_smoother_snap_tests {
    use super::*;
    use crate::{
        buffer_pool::PooledBuffer,
        graph::{AudioBufferPool, DataValue, ProcessContext, node::GraphNode},
    };

    const SR: f64 = 48_000.0;
    const BLOCK: usize = 64;
    const CHANNELS: usize = 2;
    const VOICES: usize = 4;
    const LOCKED_GAIN: f32 = 0.25;
    const LOCKED_PAN: f32 = -0.5;
    const ACTIVE_GAIN: f32 = 0.8;
    const SNAP_TOL: f32 = 1.0e-6;
    const MIDI_PORT_IDX: usize = 0;

    #[test]
    fn snaps_smoothers_when_idle_and_smooths_while_voice_active() {
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut node = PolySynthNode::new(VOICES);
        node.activate_impl(SR, BLOCK);
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(SR as f32, CHANNELS, u64::MAX);

        node.set_parameter_impl("gain", DataValue::Control(LOCKED_GAIN));
        node.set_parameter_impl("pan", DataValue::Control(LOCKED_PAN));
        let mut inputs = node.create_input_batch(&mut pool);
        let midi = alloc::vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.9,
            },
        }];
        inputs.set(
            MIDI_PORT_IDX,
            DataValue::Midi(PooledBuffer::new(midi)),
            &mut pool,
        );
        let _out1 = node.process_buffer(inputs, BLOCK, &mut pool, &ctx);
        assert!((node.gain_smoother.current() - LOCKED_GAIN).abs() < SNAP_TOL);
        assert!((node.pan_smoother.current() - LOCKED_PAN).abs() < SNAP_TOL);

        node.set_parameter_impl("gain", DataValue::Control(ACTIVE_GAIN));
        let in2 = node.create_input_batch(&mut pool);
        let _out2 = node.process_buffer(in2, BLOCK, &mut pool, &ctx);
        assert!(
            node.gain_smoother.current() > LOCKED_GAIN
                && node.gain_smoother.current() < ACTIVE_GAIN
        );
    }

    #[test]
    fn stereo_unison_persists_bit_identically_after_serde_json_roundtrip() {
        use crate::data_model::NodeState;

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut original = PolySynthState::default();
        original.set_parameter("keyboard_pan", DataValue::Control(0.0));
        original.set_parameter("unison", DataValue::Control(0.75));
        original.set_parameter("spread", DataValue::Control(0.9));
        let json = serde_json::to_string(&original).expect("serialize PolySynthState");
        let reloaded: PolySynthState =
            serde_json::from_str(&json).expect("deserialize PolySynthState");

        let render_stereo = |state: PolySynthState| -> alloc::vec::Vec<f32> {
            let mut node = PolySynthNode::new(VOICES);
            node.activate_impl(SR, BLOCK);
            node.state = state;
            node.sync_fields_from_state();
            let mut pool = AudioBufferPool::new();
            let ctx = ProcessContext::new(SR as f32, CHANNELS, u64::MAX);
            let mut out_samples = alloc::vec::Vec::new();
            for blk in 0..4 {
                let mut inputs = node.create_input_batch(&mut pool);
                if blk == 0 {
                    let midi = alloc::vec![TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOn {
                            channel: 0,
                            note: 60,
                            velocity: 0.9,
                        },
                    }];
                    inputs.set(
                        MIDI_PORT_IDX,
                        DataValue::Midi(PooledBuffer::new(midi)),
                        &mut pool,
                    );
                }
                let out = node.process_buffer(inputs, BLOCK, &mut pool, &ctx);
                if let Some(DataValue::Audio(buf)) = out.get(0) {
                    out_samples.extend_from_slice(buf.as_raw());
                }
                out.return_to_pool(&mut pool);
            }
            out_samples
        };

        let orig_pcm = render_stereo(original);
        let reload_pcm = render_stereo(reloaded);
        let max_side = reload_pcm
            .as_chunks::<2>()
            .0
            .iter()
            .fold(0.0_f32, |acc, &[l, r]| acc.max((l - r).abs()));
        let max_diff = orig_pcm
            .iter()
            .zip(&reload_pcm)
            .fold(0.0_f32, |acc, (&a, &b)| acc.max((a - b).abs()));
        assert!(
            max_side > 0.01,
            "Reloaded PolySynthState with unison>0 must keep stereo width, max_side={max_side}"
        );
        assert!(
            max_diff < 1e-6,
            "Reloaded PolySynthState must match pre-save stereo unison output, max_diff={max_diff}"
        );
        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
