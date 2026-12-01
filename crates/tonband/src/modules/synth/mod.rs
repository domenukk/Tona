use alloc::vec::Vec;

use audio_engine_macros::audio_node;

use crate::{
    data_model::Waveform,
    graph::{AudioBufferPool, ProcessContext},
    modules::voice_manager::VoiceManager,
};

mod params;
#[cfg(feature = "simd")]
mod simd_render;
#[cfg(test)]
mod tests;
pub mod voice;

pub use voice::SynthVoice;

#[cfg(feature = "embedded-dsp")]
pub const DEFAULT_MAX_VOICES: usize = 4;
#[cfg(not(feature = "embedded-dsp"))]
pub const DEFAULT_MAX_VOICES: usize = 12;

/// Minimum clamped timbre value.
pub const MIN_TIMBRE: f32 = 0.0;
/// Maximum clamped timbre value.
pub const MAX_TIMBRE: f32 = 1.0;
/// Minimum clamped pulse-width duty cycle.
pub const MIN_PWM: f32 = 0.05;
/// Maximum clamped pulse-width duty cycle.
pub const MAX_PWM: f32 = 0.95;
/// Pulse-width shift added per unit of `timbre`.
pub const TIMBRE_PWM_SHIFT: f32 = 0.22;
/// Pulse-width modulation depth when `lfo_dest == LFO_DEST_PWM`.
pub const LFO_PWM_MOD_SCALE: f32 = 0.35;
/// Harmonic unison pair (`osc2 + osc3`) gain boost per unit of `timbre`.
pub const TIMBRE_HARMONIC_PAIR_BOOST: f32 = 0.35;
/// Pre-filter drive gain boost per unit of `timbre`.
pub const TIMBRE_DRIVE_BOOST: f32 = 0.45;
/// Filter cutoff brightness multiplier boost per unit of `timbre`.
pub const TIMBRE_CUTOFF_BOOST: f32 = 0.65;
/// Filter resonance boost per unit of `timbre`.
pub const TIMBRE_RES_SCALE: f32 = 0.35;

/// LFO destination index for oscillator pitch vibrato (`0`).
pub const LFO_DEST_PITCH: i32 = 0;
/// LFO destination index for VCA amplitude tremolo (`1`).
pub const LFO_DEST_AMP: i32 = 1;
/// LFO destination index for VCF filter cutoff (`2`).
pub const LFO_DEST_FILTER: i32 = 2;
/// LFO destination index for pulse-width modulation (`3`).
pub const LFO_DEST_PWM: i32 = 3;

const UNISON_PAIR_GAIN_BOOST: f32 = 0.65;
const UNISON_HEADROOM_DAMP: f32 = 0.35;
const OSC_MIX_UNITY_COMPENSATION: f32 = 2.0;
pub(super) const DEDICATED_VIBRATO_MIN_DEPTH: f32 = 1.0e-4;
pub(super) const SMOOTHSTEP_LINEAR_COEFF: f32 = 3.0;
pub(super) const SMOOTHSTEP_CUBIC_COEFF: f32 = 2.0;
const DEFAULT_OSC_MIX: f32 = 0.5;
pub(super) const DEFAULT_DECAY_RELEASE_CURVE: f32 =
    crate::dsp::envelope_dahdsr::DEFAULT_RC_DECAY_RELEASE_CURVE;
pub(super) const MAX_CONFIGURABLE_VOICES: usize = 32;
/// Fraction divisor applied to voice capacity when computing the overload emergency floor.
const EMERGENCY_VOICE_DIVISOR: usize = 4;
/// Minimum active voices always preserved under DSP overload so notes are never dropped to silence.
const EMERGENCY_MIN_VOICES: usize = 1;
/// Maximum active voices kept alive during DSP overload shedding (matches `PolySynthNode` / `DrumMachineNode`).
const EMERGENCY_MAX_VOICES: usize = 4;

use params::{
    AMP_LFO_DEPTH_SCALE, BOOL_SWITCH_THRESHOLD, DEFAULT_ATTACK_SEC, DEFAULT_CUTOFF_HZ,
    DEFAULT_DECAY_SEC, DEFAULT_DETUNE, DEFAULT_DRIVE, DEFAULT_ENV_MOD_HZ, DEFAULT_FILTER_CURVE,
    DEFAULT_FILTER_ENV_AMOUNT, DEFAULT_FILTER_KEYTRACK, DEFAULT_GAIN, DEFAULT_GLIDE_SEC,
    DEFAULT_LFO_DEPTH, DEFAULT_LFO_DEST, DEFAULT_LFO_RATE_HZ, DEFAULT_LFO_SHAPE, DEFAULT_LFO_SYNC,
    DEFAULT_MIDI_CHANNEL, DEFAULT_NOISE, DEFAULT_OSC1_WAVEFORM, DEFAULT_OSC2_WAVEFORM,
    DEFAULT_OSC3_WAVEFORM, DEFAULT_PAN, DEFAULT_PITCH_ST, DEFAULT_PWM, DEFAULT_RELEASE_SEC,
    DEFAULT_RESONANCE, DEFAULT_SAMPLE_RATE_HZ, DEFAULT_SPREAD, DEFAULT_SUB_LEVEL,
    DEFAULT_SUSTAIN_LEVEL, DEFAULT_SYNTH_RNG_SEED, DEFAULT_TIMBRE, FUNDAMENTAL_DOMINANT_HEADROOM,
    FUNDAMENTAL_DOMINANT_OSC1_GAIN, FUNDAMENTAL_DOMINANT_PAIR_GAIN, IMMEDIATE_TIMING,
    LFO_DEPTH_ACTIVE_THRESHOLD, MAX_AMP_LFO_MULT, MPE_PITCH_BEND_RANGE_ST, NOISE_ACTIVE_THRESHOLD,
    NOISE_DUCK_OSC_SLOPE, NOISE_DUCK_OSC_THRESHOLD, PITCH_ST_EPSILON, PURE_SINE_MOD_EPSILON,
    RNG_U32_MASK, SAW_UNISON_PAIR_GAIN, SAW_VOICE_HEADROOM, SMOOTHER_TIME_SEC, STEREO_CHANNELS,
    SUB_LEVEL_ACTIVE_THRESHOLD, SUB_OSC_DUTY_CYCLE, SUB_OSC_FREQ_MULT, UNIT_RATIO,
    VIBRATO_FADE_IN_RATE_HZ, VIBRATO_MOD_DEPTH, VOICE_POOL_HEADROOM, ZERO_F32,
};

#[audio_node]
#[node(name = "Synth", doc = "docs/modules/synth.md", source)]
#[inputs(
    midi(Midi, required, doc = "MIDI Input"),
    cutoff(
        Audio,
        Control,
        min = 20.0,
        max = 20000.0,
        default = 20000.0,
        unit = "Hz",
        doc = "Filter Cutoff (Hz)"
    ),
    resonance(Audio, Control, default = 0.0, doc = "Filter Resonance"),
    detune(Control, default = 0.005, doc = "Detune Amount"),
    env_mod(
        Control,
        min = -20000.0,
        max = 20000.0,
        default = 4000.0,
        unit = "Hz",
        doc = "Filter envelope amount in Hz"
    ),
    attack(
        Control,
        min = 0.0,
        max = 10.0,
        default = 0.01,
        unit = "s",
        doc = "Envelope Attack Time"
    ),
    decay(
        Control,
        min = 0.0,
        max = 10.0,
        default = 0.2,
        unit = "s",
        doc = "Envelope Decay Time"
    ),
    sustain(Control, default = 0.5, doc = "Envelope Sustain Level"),
    release(
        Control,
        min = 0.0,
        max = 10.0,
        default = 0.3,
        unit = "s",
        doc = "Envelope Release Time"
    ),
    spread(Control, default = 0.0, doc = "Stereo Spread Amount"),
    drive(Control, default = 0.0, doc = "Drive/Distortion Amount"),
    noise(Control, default = 0.0, doc = "Noise Level"),
    timbre(Control, default = 0.0, doc = "Timbre / Brightness"),
    lfo_rate(
        Control,
        min = 0.01,
        max = 50.0,
        default = 3.0,
        unit = "Hz",
        doc = "LFO Rate"
    ),
    lfo_depth(Control, default = 0.0, doc = "LFO Depth"),
    lfo_shape(
        Control,
        min = 0.0,
        max = 3.0,
        default = 3.0,
        integer,
        labels = ["saw", "square", "triangle", "sine"],
        doc = "LFO Waveform (0=Saw 1=Sq 2=Tri 3=Sin)"
    ),
    lfo_dest(
        Control,
        min = 0.0,
        max = 3.0,
        default = 0.0,
        integer,
        labels = ["pitch", "amp", "filter", "pwm"],
        doc = "LFO Destination (0=Pitch 1=Amp 2=Filter 3=PWM)"
    ),
    lfo_sync(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        boolean,
        doc = "LFO Sync to Transport"
    ),
    pwm(Control, default = 0.5, doc = "Pulse Width Modulation"),
    pitch(
        Control,
        min = -48.0,
        max = 48.0,
        default = 0.0,
        unit = "st",
        doc = "Pitch Offset (Semitones)"
    ),
    osc1_waveform(
        Control,
        min = 0.0,
        max = 3.0,
        default = 0.0,
        integer,
        labels = ["saw", "square", "triangle", "sine"],
        doc = "OSC 1 Waveform (0=Saw 1=Sq 2=Tri 3=Sin)"
    ),
    osc2_waveform(
        Control,
        min = 0.0,
        max = 3.0,
        default = 0.0,
        integer,
        labels = ["saw", "square", "triangle", "sine"],
        doc = "OSC 2 Waveform (0=Saw 1=Sq 2=Tri 3=Sin)"
    ),
    osc3_waveform(
        Control,
        min = 0.0,
        max = 3.0,
        default = 1.0,
        integer,
        labels = ["saw", "square", "triangle", "sine"],
        doc = "OSC 3 Waveform (0=Saw 1=Sq 2=Tri 3=Sin)"
    ),
    pan(Control, default = 0.0, min = -1.0, max = 1.0, doc = "Track stereo position"),
    gain(Audio, Control, default = 1.0, min = 0.0, max = 4.0, doc = "Output Gain")
)]
#[outputs(out(Audio, required, doc = "Audio Output"))]
#[derive(Debug)]
pub struct SynthNode {
    pub voice_mgr: VoiceManager<SynthVoice>,
    pub max_voices: usize,
    pub gain: f32,
    pub pitch: f32,
    pub detune: f32,
    pub cutoff: f32,
    pub resonance: f32,
    pub cutoff_smoother: crate::dsp::ParameterSmoother,
    pub resonance_smoother: crate::dsp::ParameterSmoother,
    /// Smooths track pan changes (per-step pan locks) so position jumps never click.
    pub pan_smoother: crate::graph::GraphParameterSmoother,
    pub sample_rate: f32,
    pub env_mod: f32,
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub filter_attack: f32,
    pub filter_hold: f32,
    pub filter_decay: f32,
    pub filter_sustain: f32,
    pub filter_release: f32,
    pub filter_env_amount: f32,
    pub filter_keytrack: f32,
    pub attack_curve: f32,
    pub decay_curve: f32,
    pub release_curve: f32,
    pub filter_attack_curve: f32,
    pub filter_decay_curve: f32,
    pub filter_release_curve: f32,
    pub has_custom_filter_adsr: bool,
    pub has_custom_filter_hold: bool,
    pub legato: bool,
    pub velocity_matrix: crate::dsp::velocity_matrix::VelocityMatrix,
    pub spread: f32,
    pub drive: f32,
    pub noise: f32,
    pub timbre: f32,
    pub pwm: f32,
    pub lfo_rate: f32,
    pub lfo_depth: f32,
    pub lfo_shape: f32,
    pub lfo_dest: f32,
    pub lfo_sync: f32,
    pub osc1_waveform: f32,
    pub osc2_waveform: f32,
    pub osc3_waveform: f32,
    pub sub_level: f32,
    pub glide: f32,
    pub filter_type: f32,
    pub unison: f32,
    pub osc_mix: f32,
    pub vibrato_rate: f32,
    pub vibrato_depth: f32,
    pub vibrato_delay: f32,
    #[parameter(label = "Pitch Env Amount", min = -48.0, max = 48.0, default = 0.0, unit = "st")]
    pub pitch_env_amount: f32,
    #[parameter(
        label = "Pitch Attack",
        min = 0.0,
        max = 5.0,
        default = 0.0,
        unit = "s"
    )]
    pub pitch_attack: f32,
    #[parameter(
        label = "Pitch Decay",
        min = 0.001,
        max = 5.0,
        default = 0.12,
        unit = "s"
    )]
    pub pitch_decay: f32,
    #[parameter(label = "Pitch Sustain", min = 0.0, max = 1.0, default = 0.0)]
    pub pitch_sustain: f32,
    #[parameter(
        label = "Pitch Release",
        min = 0.001,
        max = 5.0,
        default = 0.08,
        unit = "s"
    )]
    pub pitch_release: f32,
    pub last_note: f32,
    pub rng: fast_rands::StdRand,
    pub cutoff_idx: Option<usize>,
    pub resonance_idx: Option<usize>,
    pub param_indices_checked: bool,
    pub smoothers_initialized: bool,
    pub last_cutoff_input: f32,
    pub last_resonance_input: f32,
    pub midi_cutoff_override: Option<f32>,
    pub midi_resonance_override: Option<f32>,
    pub osc2_explicit: bool,
    pub osc3_explicit: bool,
    pub sub_explicit: bool,
    pub env_mod_explicit: bool,
    pub tuning_table: Option<alloc::sync::Arc<crate::tuning::Tuning>>,
    pub dc_x: [f32; STEREO_CHANNELS],
    pub dc_y: [f32; STEREO_CHANNELS],
}

impl SynthNode {
    /// `new()` function with configurable polyphony.
    #[must_use]
    pub fn new(max_voices: usize) -> Self {
        let max_voices = max_voices.clamp(1, MAX_CONFIGURABLE_VOICES);
        let pool_size = max_voices + VOICE_POOL_HEADROOM;
        let mut voice_mgr: VoiceManager<SynthVoice> =
            VoiceManager::with_max_voices(pool_size, max_voices);
        for voice in &mut voice_mgr.voices {
            voice.set_sample_rate(DEFAULT_SAMPLE_RATE_HZ);
        }
        Self {
            voice_mgr,
            max_voices,
            gain: DEFAULT_GAIN,
            pitch: DEFAULT_PITCH_ST,
            detune: DEFAULT_DETUNE,
            cutoff: DEFAULT_CUTOFF_HZ,
            resonance: DEFAULT_RESONANCE,
            cutoff_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_CUTOFF_HZ,
                SMOOTHER_TIME_SEC,
                DEFAULT_SAMPLE_RATE_HZ,
            ),
            resonance_smoother: crate::dsp::ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_RESONANCE,
                SMOOTHER_TIME_SEC,
                DEFAULT_SAMPLE_RATE_HZ,
            ),
            pan_smoother: crate::graph::GraphParameterSmoother::new(DEFAULT_PAN),
            pan: DEFAULT_PAN,
            sample_rate: DEFAULT_SAMPLE_RATE_HZ,
            env_mod: DEFAULT_ENV_MOD_HZ,
            attack: DEFAULT_ATTACK_SEC,
            hold: ZERO_F32,
            decay: DEFAULT_DECAY_SEC,
            sustain: DEFAULT_SUSTAIN_LEVEL,
            release: DEFAULT_RELEASE_SEC,
            filter_attack: DEFAULT_ATTACK_SEC,
            filter_hold: ZERO_F32,
            filter_decay: DEFAULT_DECAY_SEC,
            filter_sustain: DEFAULT_SUSTAIN_LEVEL,
            filter_release: DEFAULT_RELEASE_SEC,
            filter_env_amount: DEFAULT_FILTER_ENV_AMOUNT,
            filter_keytrack: DEFAULT_FILTER_KEYTRACK,
            attack_curve: DEFAULT_FILTER_CURVE,
            decay_curve: DEFAULT_DECAY_RELEASE_CURVE,
            release_curve: DEFAULT_DECAY_RELEASE_CURVE,
            filter_attack_curve: DEFAULT_FILTER_CURVE,
            filter_decay_curve: DEFAULT_DECAY_RELEASE_CURVE,
            filter_release_curve: DEFAULT_DECAY_RELEASE_CURVE,
            has_custom_filter_adsr: false,
            has_custom_filter_hold: false,
            legato: false,
            velocity_matrix: crate::dsp::velocity_matrix::VelocityMatrix::default_synth(),
            spread: DEFAULT_SPREAD,
            drive: DEFAULT_DRIVE,
            noise: DEFAULT_NOISE,
            timbre: DEFAULT_TIMBRE,
            pwm: DEFAULT_PWM,
            lfo_rate: DEFAULT_LFO_RATE_HZ,
            lfo_depth: DEFAULT_LFO_DEPTH,
            lfo_shape: DEFAULT_LFO_SHAPE,
            lfo_dest: DEFAULT_LFO_DEST,
            lfo_sync: DEFAULT_LFO_SYNC,
            osc1_waveform: DEFAULT_OSC1_WAVEFORM,
            osc2_waveform: DEFAULT_OSC2_WAVEFORM,
            osc3_waveform: DEFAULT_OSC3_WAVEFORM,
            sub_level: DEFAULT_SUB_LEVEL,
            glide: DEFAULT_GLIDE_SEC,
            filter_type: ZERO_F32,
            unison: ZERO_F32,
            osc_mix: DEFAULT_OSC_MIX,
            vibrato_rate: ZERO_F32,
            vibrato_depth: ZERO_F32,
            vibrato_delay: ZERO_F32,
            pitch_env_amount: ZERO_F32,
            pitch_attack: ZERO_F32,
            pitch_decay: params::DEFAULT_PITCH_DECAY_SEC,
            pitch_sustain: ZERO_F32,
            pitch_release: params::DEFAULT_PITCH_RELEASE_SEC,
            last_note: ZERO_F32,
            rng: fast_rands::StdRand::with_seed(DEFAULT_SYNTH_RNG_SEED),
            cutoff_idx: None,
            resonance_idx: None,
            param_indices_checked: false,
            smoothers_initialized: false,
            last_cutoff_input: DEFAULT_CUTOFF_HZ,
            last_resonance_input: DEFAULT_RESONANCE,
            midi_cutoff_override: None,
            midi_resonance_override: None,
            osc2_explicit: false,
            osc3_explicit: false,
            sub_explicit: false,
            env_mod_explicit: false,
            tuning_table: None,
            dc_x: [ZERO_F32; STEREO_CHANNELS],
            dc_y: [ZERO_F32; STEREO_CHANNELS],
        }
    }

    /// Trigger a voice with random pan spread.
    pub fn trigger(&mut self, note: u8, channel: u8) {
        self.update_active_voice_params(self.sample_rate);
        let pan_val = self.random_pan();
        self.voice_mgr.trigger(
            note,
            channel,
            voice::DEFAULT_FULL_VELOCITY,
            self.sample_rate,
            pan_val,
        );
        self.update_active_voice_params(self.sample_rate);
    }

    /// Release all voices matching note + channel.
    pub fn release(&mut self, note: u8, channel: u8) {
        self.voice_mgr.release(note, channel);
    }

    /// Generate a random pan value scaled by spread (centered when in legato mode).
    pub(crate) fn random_pan(&mut self) -> f32 {
        use fast_rands::Rand;
        if self.legato {
            return ZERO_F32;
        }
        let rng_val = (self.rng.next() & RNG_U32_MASK) as u32;
        crate::fast_math::fast_random_sym(rng_val) * self.spread
    }

    pub fn handle_midi_event_impl(&mut self, event: crate::events::TimedMidiEvent) {
        self.voice_mgr.pending_midi.push(event);
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        use crate::buffer_pool::Poolable;
        match message {
            crate::graph::GraphMessage::HardStop => {
                self.voice_mgr.pending_midi.clear();
                for voice in &mut self.voice_mgr.voices {
                    voice.hard_stop();
                }
            }
            crate::graph::GraphMessage::TriggerNote { note, velocity } => {
                self.voice_mgr
                    .pending_midi
                    .push(crate::events::TimedMidiEvent {
                        timing: IMMEDIATE_TIMING,
                        event: crate::events::MidiEvent::NoteOn {
                            channel: DEFAULT_MIDI_CHANNEL,
                            note,
                            velocity,
                        },
                    });
            }
            crate::graph::GraphMessage::ReleaseNote { note } => {
                self.voice_mgr
                    .pending_midi
                    .push(crate::events::TimedMidiEvent {
                        timing: IMMEDIATE_TIMING,
                        event: crate::events::MidiEvent::NoteOff {
                            channel: DEFAULT_MIDI_CHANNEL,
                            note,
                            velocity: ZERO_F32,
                        },
                    });
            }
            crate::graph::GraphMessage::MidiEvent(events) => {
                self.voice_mgr.pending_midi.extend_from_slice(&events);
                crate::events::TimedMidiEvent::return_to_global(events);
            }
            crate::graph::GraphMessage::LoadScl { data } => {
                super::tuning_helpers::apply_load_scl(&mut self.tuning_table, &data);
            }
            crate::graph::GraphMessage::KillLowestPriorityVoice => {
                self.voice_mgr.kill_lowest_priority_voice(self.sample_rate);
            }
            crate::graph::GraphMessage::LoadKbm { data } => {
                super::tuning_helpers::apply_load_kbm(&mut self.tuning_table, &data);
            }
            crate::graph::GraphMessage::Custom(state_any) => {
                if let Some(state) = state_any.as_any().downcast_ref::<SynthState>() {
                    self.apply_synth_state(state);
                }
            }
            _ => {
                crate::logging::debug!(
                    "Unhandled message in SynthNode::handle_message: {message:?}"
                );
            }
        }
    }

    #[must_use]
    pub fn active_voices_impl(&self) -> u32 {
        self.voice_mgr
            .voices
            .iter()
            .filter(|v| v.active && !v.dying)
            .count() as u32
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub fn process(
        &mut self,
        inputs: SynthNodeInputs,
        outputs: &mut SynthNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);
        self.sync_parameters_from_inputs(&inputs, sample_rate);

        self.voice_mgr.ingest_midi(inputs.midi, pool);
        self.voice_mgr.populate_sorted_midi(frames);

        let mut out_buf = pool.get_audio_buffer(frames, channels);
        let o_raw = out_buf.as_raw_mut();
        o_raw.fill(ZERO_F32);

        let cutoff_in = inputs.cutoff.as_option_slice();
        let res_in = inputs.resonance.as_option_slice();
        let gain_modulated = inputs.gain.as_option_slice().is_some();
        let mut has_active = false;

        let mut cur_frame = 0usize;
        let mut ev_idx = 0usize;
        while let Some(slice) =
            self.voice_mgr
                .sorted_midi_scratch
                .next_slice_range(frames, &mut cur_frame, &mut ev_idx)
        {
            if slice.event_start < slice.event_end {
                for idx in slice.event_start..slice.event_end {
                    let ev = self.voice_mgr.sorted_midi_scratch.as_slice()[idx];
                    self.dispatch_subblock_midi_events(core::slice::from_ref(&ev), sample_rate);
                }
            }

            if !slice.is_empty() {
                let slice_active = self.render_voices(RenderConfig {
                    o_raw,
                    start_frame: slice.start_frame,
                    end_frame: slice.end_frame,
                    channels,
                    sample_rate,
                    cutoff_in,
                    res_in,
                    gain_modulated,
                    context,
                });
                has_active |= slice_active;
            }
        }

        if gain_modulated && has_active {
            Self::apply_gain_modulation(o_raw, inputs.gain, frames, channels);
        }
        self.finalize_output_buffer(&mut out_buf, frames, channels, has_active);
        outputs.set_out(out_buf, pool);
    }
}

/// Explicit unit for filter envelope cutoff modulation, avoiding Hz/semitone range collisions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum FilterEnvMod {
    /// Additive frequency offset in Hz (`env_mod` parameter).
    Hz(f32),
    /// Multiplicative pitch offset in semitones (`filter_env_amount` parameter).
    Semitones(f32),
}

#[derive(Debug, Clone)]
pub(super) struct SynthVoiceParams {
    pub(super) gain: f32,
    pub(super) osc2_detune_ratio: f32,
    pub(super) osc3_detune_ratio: f32,
    pub(super) lfo_depth: f32,
    pub(super) lfo_dest_idx: i32,
    pub(super) lfo_waveform: Waveform,
    pub(super) vibrato_rate: f32,
    pub(super) vibrato_depth: f32,
    pub(super) vibrato_delay: f32,
    pub(super) pitch_env_amount: f32,
    pub(super) inv_sr: f32,
    pub(super) env_mod: FilterEnvMod,
    pub(super) env_mod_explicit: bool,
    pub(super) filter_keytrack: f32,
    pub(super) noise: f32,
    pub(super) pwm: f32,
    pub(super) osc1_waveform: Waveform,
    pub(super) osc2_waveform: Waveform,
    pub(super) osc3_waveform: Waveform,
    pub(super) sub_level: f32,
    pub(super) glide_coeff: f32,
    pub(super) drive_gain: f32,
    pub(super) pressure: f32,
    pub(super) timbre: f32,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct VoiceMixGains {
    pub(super) osc1_gain: f32,
    pub(super) pair_gain: f32,
    pub(super) osc_scale: f32,
    pub(super) voice_headroom: f32,
    pub(super) eff_drive_gain: f32,
    pub(super) base_pwm: f32,
    pub(super) noise_lp_coeff: f32,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct VoiceFilterMod {
    pub(super) vel_cutoff_mult: f32,
    pub(super) env_mod: FilterEnvMod,
    pub(super) env_mod_explicit: bool,
    pub(super) filter_env_scale: f32,
    pub(super) pressure_hz: f32,
    pub(super) timbre_res: f32,
    pub(super) voice_res: f32,
    pub(super) lfo_to_filter: bool,
    pub(super) inv_sr: f32,
}

#[derive(Debug)]
pub(super) struct SynthRenderContext<'a> {
    pub(super) o_raw: &'a mut [f32],
    pub(super) end_frame: usize,
    pub(super) channels: usize,
    pub(super) sample_rate: f32,
    pub(super) lfo_inc: f32,
    pub(super) inc_base: f32,
    pub(super) left_gain: f32,
    pub(super) right_gain: f32,
    pub(super) mix_gains: VoiceMixGains,
}

#[derive(Debug)]
pub(super) struct FilterInputs<'a> {
    pub(super) cutoff_in: Option<&'a [f32]>,
    pub(super) res_in: Option<&'a [f32]>,
    pub(super) param_cutoff: Option<&'a [f32]>,
    pub(super) param_res: Option<&'a [f32]>,
}

#[derive(Debug)]
struct RenderConfig<'a> {
    pub o_raw: &'a mut [f32],
    pub start_frame: usize,
    pub end_frame: usize,
    pub channels: usize,
    pub sample_rate: f32,
    pub cutoff_in: Option<&'a [f32]>,
    pub res_in: Option<&'a [f32]>,
    pub gain_modulated: bool,
    pub context: &'a ProcessContext<'a>,
}

impl SynthNode {
    pub(in crate::modules::synth) fn compute_voice_inc_base(
        tuning_table: Option<&alloc::sync::Arc<crate::tuning::Tuning>>,
        pitch_st: f32,
        voice: &SynthVoice,
        inv_sr: f32,
    ) -> f32 {
        let freq = if let Some(tuning) = tuning_table {
            tuning.note_to_freq(voice.note)
        } else {
            crate::fast_math::midi_note_to_freq(voice.note)
        };
        let bend_ratio = if voice.pitch_bend.abs() > f32::EPSILON {
            crate::fast_math::semitone_ratio(voice.pitch_bend * MPE_PITCH_BEND_RANGE_ST)
        } else {
            UNIT_RATIO
        };
        let pitch_ratio = if pitch_st.abs() > f32::EPSILON {
            crate::fast_math::semitone_ratio(pitch_st)
        } else {
            UNIT_RATIO
        };
        freq * bend_ratio * pitch_ratio * inv_sr
    }

    fn advance_idle_smoothers(
        &mut self,
        start_frame: usize,
        end_frame: usize,
        param_cutoff: Option<&[f32]>,
        param_res: Option<&[f32]>,
    ) {
        let len = end_frame.saturating_sub(start_frame);
        if let Some(slice) = param_cutoff {
            for &target in &slice[start_frame..end_frame] {
                self.cutoff_smoother.set_target(target);
                self.cutoff_smoother.process();
            }
        } else {
            self.cutoff_smoother.advance_n(len);
        }
        if let Some(slice) = param_res {
            for &target in &slice[start_frame..end_frame] {
                self.resonance_smoother.set_target(target);
                self.resonance_smoother.process();
            }
        } else {
            self.resonance_smoother.advance_n(len);
        }
    }

    /// Sheds lowest-priority excess voices during DSP overload while preserving at least
    /// `floor` (`>= 1`) active voices so freshly triggered or monophonic notes are never dropped.
    fn shed_excess_voices_to_floor(
        &mut self,
        floor: usize,
        mut non_dying_active: usize,
        sample_rate: f32,
    ) {
        use crate::modules::voice_manager::Voice;
        while non_dying_active > floor {
            let mut lowest_idx: Option<usize> = None;
            let mut lowest_priority = f32::INFINITY;
            for (idx, voice) in self.voice_mgr.voices.iter().enumerate() {
                if !voice.active || voice.dying || voice.env.is_fade_out {
                    continue;
                }
                let priority = voice.steal_priority();
                if priority < lowest_priority {
                    lowest_priority = priority;
                    lowest_idx = Some(idx);
                }
            }
            let Some(idx) = lowest_idx else {
                break;
            };
            self.voice_mgr.voices[idx].trigger_release_fast(sample_rate);
            non_dying_active -= 1;
        }
    }

    fn prepare_active_voices_for_slice(
        &mut self,
        start_frame: usize,
        sample_rate: f32,
        context: &ProcessContext<'_>,
    ) -> bool {
        let mut has_active = false;
        let mut non_dying_active = 0usize;
        let budget_exceeded = context.budget_exceeded();
        let sync_lfo = self.lfo_sync > BOOL_SWITCH_THRESHOLD && context.transport.playing;
        let sync_phase = if sync_lfo {
            let abs_pos = context
                .transport
                .position_samples
                .wrapping_add(start_frame as i64) as u64;
            let phase_inc = crate::fast_math::SampleRatePhaseScale::from_sample_rate(sample_rate)
                .hz_to_inc_u64(self.lfo_rate);
            crate::fast_math::phase_u64_to_unit_f32(abs_pos.wrapping_mul(phase_inc))
        } else {
            ZERO_F32
        };
        for voice in &mut self.voice_mgr.voices {
            if voice.is_amp_env_idle() {
                voice.active = false;
                voice.dying = false;
                continue;
            }
            if !voice.dying && !voice.env.is_fade_out {
                non_dying_active += 1;
            }
            if sync_lfo {
                voice.lfo.phase = sync_phase;
            }
            has_active = true;
        }
        if budget_exceeded {
            let emergency_floor = (self.voice_mgr.max_voices / EMERGENCY_VOICE_DIVISOR)
                .clamp(EMERGENCY_MIN_VOICES, EMERGENCY_MAX_VOICES);
            if non_dying_active > emergency_floor {
                self.shed_excess_voices_to_floor(emergency_floor, non_dying_active, sample_rate);
            }
        }
        has_active
    }

    fn render_voices(&mut self, config: RenderConfig) -> bool {
        let o_raw = config.o_raw;
        let start_frame = config.start_frame;
        let end_frame = config.end_frame;
        let channels = config.channels;
        let sample_rate = config.sample_rate;
        let context = config.context;

        let inv_sr = UNIT_RATIO / sample_rate;
        let lfo_inc = self.lfo_rate * inv_sr;

        self.ensure_param_indices(context);
        let param_cutoff = self
            .cutoff_idx
            .and_then(|idx| context.get_parameter_slice_by_idx(idx));
        let param_res = self
            .resonance_idx
            .and_then(|idx| context.get_parameter_slice_by_idx(idx));

        let voice_gain = if config.gain_modulated {
            UNIT_RATIO
        } else {
            self.gain
        };
        let mut voice_params = self.build_voice_params_with_gain(voice_gain);
        let initial_cutoff_smoother = self.cutoff_smoother.clone();
        let initial_res_smoother = self.resonance_smoother.clone();
        let mut stepped_smoothers = None;
        let filter_inputs = FilterInputs {
            cutoff_in: config.cutoff_in,
            res_in: config.res_in,
            param_cutoff,
            param_res,
        };
        let has_active = self.prepare_active_voices_for_slice(start_frame, sample_rate, context);

        #[cfg(feature = "simd")]
        let handled_mask = if has_active {
            self.try_render_voices_lockstep_simd(
                o_raw,
                (start_frame, end_frame, channels, sample_rate, lfo_inc),
                &voice_params,
                &filter_inputs,
                (&initial_cutoff_smoother, &initial_res_smoother),
                &mut stepped_smoothers,
            )
        } else {
            0_u64
        };
        #[cfg(not(feature = "simd"))]
        let handled_mask = 0_u64;

        for (slot_idx, voice) in self.voice_mgr.voices.iter_mut().enumerate() {
            if !voice.active
                || (slot_idx < u64::BITS as usize && (handled_mask & (1_u64 << slot_idx)) != 0)
            {
                continue;
            }
            let inc_base =
                Self::compute_voice_inc_base(self.tuning_table.as_ref(), self.pitch, voice, inv_sr);
            let (left_gain, right_gain) =
                crate::graph::buffers::audio_buffer::stereo_balance_gains(voice.pan);
            voice_params.pressure = voice.pressure;
            voice_params.timbre = (self.timbre + voice.timbre).clamp(MIN_TIMBRE, MAX_TIMBRE);
            let mix_gains =
                Self::build_voice_mix_gains_with_unison(&voice_params, self.unison, self.osc_mix);
            let mut ctx = SynthRenderContext {
                o_raw,
                end_frame,
                channels,
                sample_rate,
                lfo_inc,
                inc_base,
                left_gain,
                right_gain,
                mix_gains,
            };
            let mut voice_cutoff_smoother = initial_cutoff_smoother.clone();
            let mut voice_res_smoother = initial_res_smoother.clone();
            Self::dispatch_voice_render(
                voice,
                &mut voice_cutoff_smoother,
                &mut voice_res_smoother,
                &voice_params,
                &mut ctx,
                &filter_inputs,
                start_frame,
            );
            if stepped_smoothers.is_none() {
                stepped_smoothers = Some((voice_cutoff_smoother, voice_res_smoother));
            }
        }
        if let Some((cs, rs)) = stepped_smoothers {
            self.cutoff_smoother = cs;
            self.resonance_smoother = rs;
        } else {
            self.advance_idle_smoothers(start_frame, end_frame, param_cutoff, param_res);
        }
        has_active
    }

    #[inline]
    fn dispatch_voice_render(
        voice: &mut SynthVoice,
        cutoff_smoother: &mut crate::dsp::ParameterSmoother,
        resonance_smoother: &mut crate::dsp::ParameterSmoother,
        params: &SynthVoiceParams,
        ctx: &mut SynthRenderContext,
        filter_inputs: &FilterInputs,
        start_frame: usize,
    ) {
        #[cfg(feature = "simd")]
        {
            Self::render_voice_simd(
                voice,
                cutoff_smoother,
                resonance_smoother,
                params,
                ctx,
                filter_inputs,
                start_frame,
            );
        }
        #[cfg(not(feature = "simd"))]
        {
            Self::render_voice_scalar(
                voice,
                cutoff_smoother,
                resonance_smoother,
                params,
                ctx,
                filter_inputs,
                start_frame,
            );
        }
    }

    #[cfg(test)]
    #[inline(always)]
    fn build_voice_mix_gains(params: &SynthVoiceParams) -> VoiceMixGains {
        Self::build_voice_mix_gains_with_unison(params, ZERO_F32, DEFAULT_OSC_MIX)
    }

    #[inline(always)]
    pub(super) fn build_voice_mix_gains_with_unison(
        params: &SynthVoiceParams,
        unison: f32,
        osc_mix: f32,
    ) -> VoiceMixGains {
        let osc_scale = if params.noise > NOISE_DUCK_OSC_THRESHOLD {
            ((UNIT_RATIO - params.noise) * NOISE_DUCK_OSC_SLOPE).clamp(ZERO_F32, UNIT_RATIO)
        } else {
            UNIT_RATIO
        };
        let harmonic_pair_boost = UNIT_RATIO
            + params.timbre * TIMBRE_HARMONIC_PAIR_BOOST
            + unison * UNISON_PAIR_GAIN_BOOST;
        let osc1_mix_scale = (UNIT_RATIO - osc_mix) * OSC_MIX_UNITY_COMPENSATION;
        let pair_mix_scale = osc_mix * OSC_MIX_UNITY_COMPENSATION;
        let (base_osc1_gain, base_pair_gain, base_headroom) =
            if params.osc1_waveform == Waveform::Saw {
                (
                    UNIT_RATIO,
                    SAW_UNISON_PAIR_GAIN * harmonic_pair_boost,
                    SAW_VOICE_HEADROOM,
                )
            } else {
                (
                    FUNDAMENTAL_DOMINANT_OSC1_GAIN,
                    FUNDAMENTAL_DOMINANT_PAIR_GAIN * harmonic_pair_boost,
                    FUNDAMENTAL_DOMINANT_HEADROOM,
                )
            };
        let pure_single_sine = params.osc1_waveform == Waveform::Sine
            && params.osc2_waveform == Waveform::Sine
            && params.osc3_waveform == Waveform::Sine
            && unison <= PURE_SINE_MOD_EPSILON
            && params.timbre <= PURE_SINE_MOD_EPSILON;
        let osc1_gain = base_osc1_gain * osc1_mix_scale;
        let pair_gain = if pure_single_sine {
            ZERO_F32
        } else {
            base_pair_gain * pair_mix_scale
        };
        let voice_headroom = base_headroom / (UNIT_RATIO + unison * UNISON_HEADROOM_DAMP);
        let noise_lp_coeff = if params.noise > NOISE_ACTIVE_THRESHOLD {
            voice::synth_noise_lp_coeff_from_inv_sr(params.inv_sr)
        } else {
            ZERO_F32
        };
        VoiceMixGains {
            osc1_gain,
            pair_gain,
            osc_scale,
            voice_headroom,
            eff_drive_gain: params.drive_gain * (UNIT_RATIO + params.timbre * TIMBRE_DRIVE_BOOST),
            base_pwm: (params.pwm + params.timbre * TIMBRE_PWM_SHIFT).clamp(MIN_PWM, MAX_PWM),
            noise_lp_coeff,
        }
    }

    #[inline(always)]
    fn mix_oscillator_voices_fast(
        s1: f32,
        s2: f32,
        s3: f32,
        s_sub: f32,
        sn: f32,
        gains: &VoiceMixGains,
    ) -> f32 {
        ((s1 * gains.osc1_gain + (s2 + s3) * gains.pair_gain + s_sub) * gains.osc_scale + sn)
            * gains.voice_headroom
    }

    #[cfg(test)]
    pub(in crate::modules::synth) fn generate_mixed_oscillator_signal_scalar(
        voice: &mut SynthVoice,
        lfo_inc: f32,
        inc_base: f32,
        params: &SynthVoiceParams,
    ) -> (f32, f32, f32, f32) {
        let mix_gains = Self::build_voice_mix_gains(params);
        Self::generate_mixed_oscillator_signal_with_gains(
            voice, lfo_inc, inc_base, params, &mix_gains,
        )
    }

    #[inline]
    pub(in crate::modules::synth) fn generate_mixed_oscillator_signal_with_gains(
        voice: &mut SynthVoice,
        lfo_inc: f32,
        inc_base: f32,
        params: &SynthVoiceParams,
        mix_gains: &VoiceMixGains,
    ) -> (f32, f32, f32, f32) {
        let target_note = f32::from(voice.note);
        if voice.current_note <= ZERO_F32 || params.glide_coeff >= UNIT_RATIO {
            voice.current_note = target_note;
        } else {
            voice.current_note += (target_note - voice.current_note) * params.glide_coeff;
        }
        let glide_diff = voice.current_note - target_note;
        let inc_glided = if glide_diff.abs() > PITCH_ST_EPSILON {
            inc_base * crate::fast_math::semitone_ratio(glide_diff)
        } else {
            inc_base
        };

        voice.note_age_samples = voice.note_age_samples.saturating_add(1);
        let lfo_val = if params.lfo_depth > LFO_DEPTH_ACTIVE_THRESHOLD {
            voice.lfo.process_sample(lfo_inc, params.lfo_waveform) * params.lfo_depth
        } else {
            ZERO_F32
        };
        let dest = params.lfo_dest_idx;
        let vib_fade_step = (params.inv_sr * VIBRATO_FADE_IN_RATE_HZ).min(UNIT_RATIO);
        let vib_fade = (voice.note_age_samples as f32 * vib_fade_step).clamp(ZERO_F32, UNIT_RATIO);
        let vib_mod = if dest == LFO_DEST_PITCH {
            UNIT_RATIO + lfo_val * VIBRATO_MOD_DEPTH * vib_fade
        } else {
            UNIT_RATIO
        };
        let dedicated_vib_ratio = if params.vibrato_depth > DEDICATED_VIBRATO_MIN_DEPTH
            && params.vibrato_rate > ZERO_F32
        {
            let note_age_sec = (voice.note_age_samples as f32) * params.inv_sr;
            let fade = if params.vibrato_delay > ZERO_F32 {
                let x = (note_age_sec / params.vibrato_delay).clamp(ZERO_F32, UNIT_RATIO);
                x * x * (SMOOTHSTEP_LINEAR_COEFF - SMOOTHSTEP_CUBIC_COEFF * x)
            } else {
                UNIT_RATIO
            };
            let vib_sin = crate::fast_math::fast_sin_norm(voice.vibrato_phase);
            voice.vibrato_phase += params.vibrato_rate * params.inv_sr;
            if voice.vibrato_phase >= UNIT_RATIO {
                voice.vibrato_phase -= UNIT_RATIO;
            }
            crate::fast_math::semitone_ratio(params.vibrato_depth * fade * vib_sin)
        } else {
            UNIT_RATIO
        };
        let amp_lfo = if dest == LFO_DEST_AMP {
            (UNIT_RATIO + lfo_val * AMP_LFO_DEPTH_SCALE).clamp(ZERO_F32, MAX_AMP_LFO_MULT)
        } else {
            UNIT_RATIO
        };
        let eff_pwm = if dest == LFO_DEST_PWM {
            (mix_gains.base_pwm + lfo_val * LFO_PWM_MOD_SCALE).clamp(MIN_PWM, MAX_PWM)
        } else {
            mix_gains.base_pwm
        };

        let pitch_env_ratio = if params.pitch_env_amount.abs() > PITCH_ST_EPSILON {
            let p_env = voice.pitch_env.process();
            if p_env > ZERO_F32 {
                crate::fast_math::semitone_ratio(p_env * params.pitch_env_amount)
            } else {
                UNIT_RATIO
            }
        } else {
            UNIT_RATIO
        };
        let inc_mod = inc_glided * vib_mod * dedicated_vib_ratio * pitch_env_ratio;
        let (s1, s2, s3, s_sub) = if mix_gains.osc_scale > ZERO_F32 {
            let s1 = if mix_gains.osc1_gain > ZERO_F32 {
                voice
                    .osc1
                    .process_sample_pw(inc_mod, eff_pwm, params.osc1_waveform)
            } else {
                ZERO_F32
            };
            let (s2, s3) = if mix_gains.pair_gain > ZERO_F32 {
                (
                    voice.osc2.process_sample_pw(
                        inc_mod * params.osc2_detune_ratio,
                        eff_pwm,
                        params.osc2_waveform,
                    ),
                    voice.osc3.process_sample_pw(
                        inc_mod * params.osc3_detune_ratio,
                        eff_pwm,
                        params.osc3_waveform,
                    ),
                )
            } else {
                (ZERO_F32, ZERO_F32)
            };
            let s_sub = if params.sub_level > SUB_LEVEL_ACTIVE_THRESHOLD {
                voice.sub_osc.process_sample_pw(
                    inc_mod * SUB_OSC_FREQ_MULT,
                    SUB_OSC_DUTY_CYCLE,
                    Waveform::Sine,
                ) * params.sub_level
            } else {
                ZERO_F32
            };
            (s1, s2, s3, s_sub)
        } else {
            (ZERO_F32, ZERO_F32, ZERO_F32, ZERO_F32)
        };
        let sn = if params.noise > NOISE_ACTIVE_THRESHOLD {
            let raw_noise = voice.noise.process_sample();
            voice.noise_lp_state += mix_gains.noise_lp_coeff * (raw_noise - voice.noise_lp_state);
            voice.noise_lp_state * params.noise
        } else {
            ZERO_F32
        };

        let mixed = Self::mix_oscillator_voices_fast(s1, s2, s3, s_sub, sn, mix_gains);
        let driven = Self::saturate_voice_scalar(mixed * mix_gains.eff_drive_gain);
        let amp_env_val = if voice.use_amp_curve_env {
            voice.env.process();
            let lvl = voice.amp_curve_env.process();
            voice.env.current_level = lvl;
            if voice.amp_curve_env.is_idle() {
                voice.env.state = crate::dsp::EnvelopeState::Idle;
            }
            lvl
        } else {
            voice.env.process()
        };
        let filter_env_val = voice.filter_env.process();
        let amp = amp_env_val * voice.vel_mod.amp_gain * amp_lfo;

        (driven, amp, filter_env_val, lfo_val)
    }
}
