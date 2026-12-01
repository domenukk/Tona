//! Recursive embedded `Tona` sub-session module ("we have to go deeper").

use alloc::vec::Vec;

use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    constants::DEFAULT_SAMPLE_RATE,
    events::{MidiEvent, TimedMidiEvent},
    fast_math::{
        FastMathExt, ext::MissingFloatExt, fast_sin_norm, fast_tan_for_filter, fast_tanh,
        semitone_ratio,
    },
    graph::ProcessContext,
};

/// Maximum number of recursive sub-graph layers ("we have to go deeper").
pub const MAX_RECURSION_DEPTH: usize = 4;
/// Minimum recursive sub-graph depth.
pub const MIN_RECURSION_DEPTH: usize = 1;
/// Power-of-two stereo echo buffer length per channel.
pub const ECHO_BUFFER_SIZE: usize = 4096;
/// Bitmask for `ECHO_BUFFER_SIZE`.
pub const ECHO_BUFFER_MASK: usize = ECHO_BUFFER_SIZE - 1;
/// Number of built-in `Tona` programs.
pub const PROGRAM_COUNT: usize = 8;
/// Number of steps per program pattern.
pub const PATTERN_STEPS: usize = 8;

/// Default program index (`AcidInception`).
const DEFAULT_PROGRAM: f32 = 0.0;
/// Default recursion depth (`Dream`).
const DEFAULT_RECURSION: f32 = 2.0;
/// Default Macro X parameter value.
const DEFAULT_MACRO_X: f32 = 0.55;
/// Default Macro Y parameter value.
const DEFAULT_MACRO_Y: f32 = 0.45;
/// Default recursive tempo time-scale multiplier.
const DEFAULT_TIME_SCALE: f32 = 1.0;
/// Default dry/wet mix balance.
const DEFAULT_MIX: f32 = 1.0;
/// Default master output gain.
const DEFAULT_GAIN: f32 = 0.85;
/// Default root MIDI note (C3).
const DEFAULT_ROOT_MIDI: u8 = 48;
/// Initial envelope level upon reset or trigger.
const INITIAL_ENVELOPE_LEVEL: f32 = 1.0;
/// Minimum sample rate clamp in Hz.
const MIN_SAMPLE_RATE_HZ: f32 = 8000.0;
/// Minimum transposed root MIDI note.
const MIDI_NOTE_MIN: u8 = 24;
/// Maximum transposed root MIDI note.
const MIDI_NOTE_MAX: u8 = 84;
/// Maximum valid program index.
const MAX_PROGRAM_INDEX: usize = PROGRAM_COUNT - 1;
/// Minimum allowed time-scale multiplier.
const TIME_SCALE_MIN: f32 = 0.25;
/// Maximum allowed time-scale multiplier.
const TIME_SCALE_MAX: f32 = 4.0;
/// Minimum clamped transport tempo in BPM.
const BPM_MIN: f32 = 40.0;
/// Maximum clamped transport tempo in BPM.
const BPM_MAX: f32 = 240.0;
/// Seconds per minute for BPM-to-Hz conversion.
const SECONDS_PER_MINUTE: f32 = 60.0;
/// 16th-note steps per quarter-note beat.
const STEPS_PER_BEAT: f32 = 4.0;
/// Minimum stereo output channel count.
const MIN_STEREO_CHANNELS: usize = 2;
/// Phase wrap threshold for a single sequencer step or oscillator cycle.
const STEP_PHASE_WRAP: f32 = 1.0;
/// Bitmask for the 16-step bar counter.
const STEP_COUNT_MASK: usize = 15;
/// Bitmask for indexing the 8-step program pattern.
const PATTERN_STEP_MASK: usize = PATTERN_STEPS - 1;
/// Minimum trailing zeros on `current_step` for quarter-note downbeat kick triggers.
const DOWNBEAT_TRAILING_ZEROS: u32 = 2;
/// Bar step index for the syncopated accent percussion hit.
const ACCENT_DRUM_STEP: usize = 14;
/// Minimum recursion depth required to trigger the syncopated accent percussion hit.
const MIN_ACCENT_DEPTH: usize = 2;
/// Minimum emitted MIDI note number.
const EMITTED_MIDI_NOTE_MIN: f32 = 12.0;
/// Maximum emitted MIDI note number.
const EMITTED_MIDI_NOTE_MAX: f32 = 108.0;
/// Default MIDI channel for emitted note events.
const DEFAULT_MIDI_CHANNEL: u8 = 0;
/// Velocity value for emitted MIDI `NoteOff` events.
const NOTE_OFF_VELOCITY: f32 = 0.0;
/// Velocity value for emitted MIDI `NoteOn` events.
const DEFAULT_NOTE_ON_VELOCITY: f32 = 0.85;
/// Normalized parameter minimum bound.
const NORMALIZED_MIN: f32 = 0.0;
/// Normalized parameter maximum bound.
const NORMALIZED_MAX: f32 = 1.0;
/// Maximum master output gain.
const MAX_GAIN: f32 = 2.0;
/// Per-second decay coefficient for the recursive synth envelope.
const SYNTH_ENV_DECAY_RATE: f32 = 6.5;
/// Per-second decay coefficient for the percussion envelope.
const DRUM_ENV_DECAY_RATE: f32 = 18.0;
/// MIDI note number for A4 reference pitch.
const A4_MIDI_NOTE: f32 = 69.0;
/// Frequency in Hz for A4 reference pitch.
const A4_FREQ_HZ: f32 = 440.0;
/// Semitone transposition offsets per recursive layer.
const LAYER_SEMI_OFFSETS: [f32; MAX_RECURSION_DEPTH] = [0.0, 12.0, -12.0, 19.0];
/// Minimum clamped voice frequency in Hz.
const MIN_VOICE_FREQ_HZ: f32 = 24.0;
/// Maximum clamped voice frequency in Hz.
const MAX_VOICE_FREQ_HZ: f32 = 12_000.0;
/// Base FM modulator rate multiplier for layer 0.
const LAYER_MOD_RATE_BASE: f32 = 1.0;
/// Additional FM modulator rate multiplier per recursion layer.
const LAYER_MOD_RATE_STEP: f32 = 0.5;
/// Macro Y scaling factor for FM phase modulation depth.
const FM_MOD_DEPTH_SCALE: f32 = 0.45;
/// Fundamental harmonic amplitude weight in the additive saw wave.
const HARMONIC_1_WEIGHT: f32 = 0.34;
/// Second harmonic frequency multiplier.
const HARMONIC_2_MULT: f32 = 2.0;
/// Second harmonic amplitude weight in the additive saw wave.
const HARMONIC_2_WEIGHT: f32 = 0.22;
/// Third harmonic frequency multiplier.
const HARMONIC_3_MULT: f32 = 3.0;
/// Third harmonic amplitude weight in the additive saw wave.
const HARMONIC_3_WEIGHT: f32 = 0.16;
/// Fourth harmonic frequency multiplier.
const HARMONIC_4_MULT: f32 = 4.0;
/// Fourth harmonic amplitude weight in the additive saw wave.
const HARMONIC_4_WEIGHT: f32 = 0.12;
/// Fifth harmonic frequency multiplier.
const HARMONIC_5_MULT: f32 = 5.0;
/// Fifth harmonic amplitude weight in the additive saw wave.
const HARMONIC_5_WEIGHT: f32 = 0.09;
/// Sixth harmonic frequency multiplier.
const HARMONIC_6_MULT: f32 = 6.0;
/// Sixth harmonic amplitude weight in the additive saw wave.
const HARMONIC_6_WEIGHT: f32 = 0.07;
/// Eighth harmonic frequency multiplier.
const HARMONIC_8_MULT: f32 = 8.0;
/// Eighth harmonic amplitude weight in the additive saw wave.
const HARMONIC_8_WEIGHT: f32 = 0.05;
/// Base mix level of the additive saw wave in each recursive voice.
const VOICE_SAW_BASE_MIX: f32 = 0.50;
/// Macro X scaling factor for the additive saw wave mix.
const VOICE_SAW_MACRO_X_SCALE: f32 = 0.38;
/// Sub-oscillator sine mix level in each recursive voice.
const VOICE_SUB_SINE_MIX: f32 = 0.22;
/// Base stereo pan offset magnitude for alternating recursion layers.
const LAYER_BASE_PAN: f32 = 0.25;
/// Stereo pan spread multiplier per recursion layer index.
const LAYER_PAN_DEPTH_SCALE: f32 = 0.5;
/// Center pan weight for equal-sum stereo panning.
const CENTER_PAN_WEIGHT: f32 = 0.5;
/// Base frequency in Hz for the synthesized kick drum body.
const KICK_BASE_FREQ_HZ: f32 = 48.0;
/// Pitch envelope sweep range in Hz for the synthesized kick drum.
const KICK_ENV_SWEEP_HZ: f32 = 110.0;
/// Output gain for the synthesized kick drum.
const KICK_OUTPUT_GAIN: f32 = 0.55;
/// Envelope gain multiplier for odd-step hi-hat ticks.
const HAT_ODD_STEP_GAIN: f32 = 0.18;
/// Metallic harmonic phase multiplier for the hi-hat oscillator.
const HAT_HARMONIC_MULT: f32 = 13.0;
/// Minimum base cutoff frequency in Hz for the 2-pole SVF lowpass filter.
const SVF_MIN_BASE_CUTOFF_HZ: f32 = 380.0;
/// Quadratic Macro X cutoff sweep span in Hz for the SVF filter.
const SVF_MACRO_X_SPAN_HZ: f32 = 8400.0;
/// Absolute minimum clamped SVF cutoff frequency in Hz.
const SVF_CUTOFF_MIN_HZ: f32 = 80.0;
/// Maximum SVF cutoff frequency as a fraction of sample rate.
const SVF_NYQUIST_RATIO: f32 = 0.42;
/// Unmodulated damping coefficient $k$ for the 2-pole SVF.
const SVF_DAMPING_BASE: f32 = 2.0;
/// Macro Y resonance scaling factor subtracted from `SVF_DAMPING_BASE`.
const SVF_DAMPING_MACRO_Y_SCALE: f32 = 1.65;
/// Minimum SVF damping coefficient $k$ (maximum resonance).
const SVF_DAMPING_MIN: f32 = 0.25;
/// Maximum SVF damping coefficient $k$ (minimum resonance).
const SVF_DAMPING_MAX: f32 = 2.0;
/// Delay tap offset in samples for the stereo dub echo tank.
const ECHO_DELAY_SAMPLES: usize = 1800;
/// Base feedback gain for the stereo dub echo tank.
const ECHO_FEEDBACK_BASE: f32 = 0.18;
/// Macro Y feedback scaling factor for the stereo dub echo tank.
const ECHO_FEEDBACK_MACRO_Y_SCALE: f32 = 0.42;
/// Maximum clamped feedback gain for the stereo dub echo tank.
const ECHO_FEEDBACK_MAX: f32 = 0.72;
/// Feed-in gain for external dry audio into the SVF and echo tank.
const DRY_INPUT_FEED_GAIN: f32 = 0.35;
/// Trapezoidal integrator state update multiplier (`2.0 * v_i - ic_i`).
const SVF_STATE_UPDATE_MULT: f32 = 2.0;
/// Synth envelope contribution weight to the `cv_out` telemetry port.
const CV_SYNTH_ENV_WEIGHT: f32 = 0.7;
/// Drum envelope contribution weight to the `cv_out` telemetry port.
const CV_DRUM_ENV_WEIGHT: f32 = 0.3;

/// Scale intervals (in semitones from root) for the 8 inner `Tona` programs.
pub const PROGRAM_PATTERNS: [[f32; PATTERN_STEPS]; PROGRAM_COUNT] = [
    [0.0, 0.0, 12.0, 0.0, 3.0, 7.0, 10.0, 12.0], // 0: AcidInception
    [0.0, 7.0, 12.0, 7.0, 3.0, 10.0, 7.0, 15.0], // 1: BerlinSubgraph
    [0.0, 4.0, 6.0, 7.0, 11.0, 14.0, 11.0, 7.0], // 2: LydianRecursion
    [0.0, 12.0, 0.0, 10.0, 3.0, 7.0, 0.0, 12.0], // 3: BreakbeatMatrix
    [0.0, 7.0, 14.0, 19.0, 24.0, 19.0, 14.0, 7.0], // 4: FractalArp
    [0.0, 1.0, 7.0, 8.0, 12.0, 13.0, 7.0, 3.0],  // 5: GlitchWeaver
    [0.0, 5.0, 7.0, 12.0, 10.0, 7.0, 5.0, 0.0],  // 6: DubSirenTank
    [0.0, 3.0, 7.0, 10.0, 14.0, 17.0, 14.0, 10.0], // 7: CyberChoir
];

/// Recursive embedded `Tona` sub-session and fractal DSP engine ("we have to go deeper").
#[derive(Debug)]
#[audio_node]
#[node(name = "Tona", doc = "docs/modules/tonalang.md", source)]
#[inputs(
    r#in(
        Audio,
        doc = "External stereo audio input routed into the inner `Tona` FX chain"
    ),
    midi(
        Midi,
        doc = "MIDI note and pitch input transposing the inner `Tona` sub-session"
    ),
    program(
        Control,
        integer,
        default = 0.0,
        min = 0.0,
        max = 7.0,
        doc = "Inner `Tona` program preset (0: `AcidInception`, 1: `BerlinSubgraph`, 2: `LydianRecursion`, 3: `BreakbeatMatrix`, 4: `FractalArp`, 5: `GlitchWeaver`, 6: `DubSirenTank`, 7: `CyberChoir`)"
    ),
    recursion(
        Control,
        integer,
        default = 2.0,
        min = 1.0,
        max = 4.0,
        doc = "Recursive sub-graph depth (1: `Limbo`, 2: `Dream`, 3: `SubGraph`, 4: `Inception`)"
    ),
    macro_x(
        Audio,
        Control,
        default = 0.55,
        min = 0.0,
        max = 1.0,
        doc = "Inner script Macro X controlling filter cutoff and harmonic brightness"
    ),
    macro_y(
        Audio,
        Control,
        default = 0.45,
        min = 0.0,
        max = 1.0,
        doc = "Inner script Macro Y controlling resonance, FM index, and feedback morph"
    ),
    time_scale(
        Control,
        default = 1.0,
        min = 0.25,
        max = 4.0,
        doc = "Recursive tempo time-dilation multiplier across inner layers"
    ),
    mix(
        Audio,
        Control,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "Dry / Wet balance between external audio input and the inner `Tona` engine"
    ),
    gain(
        Audio,
        Control,
        default = 0.85,
        min = 0.0,
        max = 2.0,
        doc = "Master output gain of the `Tona` sub-session"
    )
)]
#[outputs(
    out(
        Audio,
        required,
        doc = "Master stereo audio output of the inner `Tona` sub-graph"
    ),
    stem_synth(Audio, doc = "Isolated recursive synth and harmonic layer stem output"),
    stem_drums(Audio, doc = "Isolated recursive rhythm and percussion stem output"),
    midi_out(Midi, doc = "Generated inner `Tona` MIDI note event stream"),
    cv_out(Control, doc = "Inner script envelope and LFO modulation telemetry")
)]
pub struct TonalangNode {
    pub sample_rate: f32,
    pub step_phase: f32,
    pub current_step: usize,
    pub root_midi: u8,
    pub layer_phases: [f32; MAX_RECURSION_DEPTH],
    pub layer_mod_phases: [f32; MAX_RECURSION_DEPTH],
    pub drum_phase: f32,
    pub drum_env: f32,
    pub synth_env: f32,
    pub svf_ic1: [f32; MIN_STEREO_CHANNELS],
    pub svf_ic2: [f32; MIN_STEREO_CHANNELS],
    pub echo_l: Vec<f32>,
    pub echo_r: Vec<f32>,
    pub echo_write: usize,
    pub last_emitted_note: u8,
}

impl Default for TonalangNode {
    fn default() -> Self {
        Self {
            program: DEFAULT_PROGRAM,
            recursion: DEFAULT_RECURSION,
            macro_x: DEFAULT_MACRO_X,
            macro_y: DEFAULT_MACRO_Y,
            time_scale: DEFAULT_TIME_SCALE,
            mix: DEFAULT_MIX,
            gain: DEFAULT_GAIN,
            sample_rate: DEFAULT_SAMPLE_RATE,
            step_phase: NORMALIZED_MIN,
            current_step: 0,
            root_midi: DEFAULT_ROOT_MIDI,
            layer_phases: [NORMALIZED_MIN; MAX_RECURSION_DEPTH],
            layer_mod_phases: [NORMALIZED_MIN; MAX_RECURSION_DEPTH],
            drum_phase: NORMALIZED_MIN,
            drum_env: INITIAL_ENVELOPE_LEVEL,
            synth_env: INITIAL_ENVELOPE_LEVEL,
            svf_ic1: [NORMALIZED_MIN; MIN_STEREO_CHANNELS],
            svf_ic2: [NORMALIZED_MIN; MIN_STEREO_CHANNELS],
            echo_l: alloc::vec![NORMALIZED_MIN; ECHO_BUFFER_SIZE],
            echo_r: alloc::vec![NORMALIZED_MIN; ECHO_BUFFER_SIZE],
            echo_write: 0,
            last_emitted_note: DEFAULT_ROOT_MIDI,
        }
    }
}

impl TonalangNode {
    /// Resets all internal oscillator phases, envelopes, filter integrators, and delay lines.
    pub fn reset_impl(&mut self) {
        self.step_phase = NORMALIZED_MIN;
        self.current_step = 0;
        self.root_midi = DEFAULT_ROOT_MIDI;
        self.layer_phases = [NORMALIZED_MIN; MAX_RECURSION_DEPTH];
        self.layer_mod_phases = [NORMALIZED_MIN; MAX_RECURSION_DEPTH];
        self.drum_phase = NORMALIZED_MIN;
        self.drum_env = INITIAL_ENVELOPE_LEVEL;
        self.synth_env = INITIAL_ENVELOPE_LEVEL;
        self.svf_ic1 = [NORMALIZED_MIN; MIN_STEREO_CHANNELS];
        self.svf_ic2 = [NORMALIZED_MIN; MIN_STEREO_CHANNELS];
        self.echo_l.fill(NORMALIZED_MIN);
        self.echo_r.fill(NORMALIZED_MIN);
        self.echo_write = 0;
        self.last_emitted_note = DEFAULT_ROOT_MIDI;
    }

    /// Updates sample rate and resets internal DSP state on graph activation.
    pub fn activate_impl(&mut self, sr: f64, _frames: usize) {
        self.sample_rate = (sr as f32).max(MIN_SAMPLE_RATE_HZ);
        self.reset_impl();
    }

    /// Processes incoming MIDI `NoteOn` events to transpose `root_midi` and retrigger `synth_env`.
    fn ingest_midi_events(&mut self, midi_events: Option<&[TimedMidiEvent]>) {
        if let Some(events) = midi_events {
            for event in events {
                if let MidiEvent::NoteOn { note, velocity, .. } = event.event
                    && velocity > NORMALIZED_MIN
                {
                    self.root_midi = note.clamp(MIDI_NOTE_MIN, MIDI_NOTE_MAX);
                    self.synth_env = INITIAL_ENVELOPE_LEVEL;
                }
            }
        }
    }

    /// Advances the internal 16th-note step clock, retriggering envelopes and emitting MIDI notes.
    fn advance_sequencer_step(
        &mut self,
        step_inc: f32,
        prog_idx: usize,
        depth: usize,
        frame: usize,
        midi_out: &mut Vec<TimedMidiEvent>,
    ) {
        self.step_phase += step_inc;
        if self.step_phase >= STEP_PHASE_WRAP {
            self.step_phase -= STEP_PHASE_WRAP;
            self.current_step = (self.current_step + 1) & STEP_COUNT_MASK;
            self.synth_env = INITIAL_ENVELOPE_LEVEL;
            if self.current_step.trailing_zeros() >= DOWNBEAT_TRAILING_ZEROS
                || (self.current_step == ACCENT_DRUM_STEP && depth >= MIN_ACCENT_DEPTH)
            {
                self.drum_env = INITIAL_ENVELOPE_LEVEL;
            }

            let semi = PROGRAM_PATTERNS[prog_idx][self.current_step & PATTERN_STEP_MASK];
            let new_note = (self.root_midi as f32 + semi)
                .round()
                .clamp(EMITTED_MIDI_NOTE_MIN, EMITTED_MIDI_NOTE_MAX)
                as u8;
            midi_out.push(TimedMidiEvent {
                timing: frame as u32,
                event: MidiEvent::NoteOff {
                    channel: DEFAULT_MIDI_CHANNEL,
                    note: self.last_emitted_note,
                    velocity: NOTE_OFF_VELOCITY,
                },
            });
            midi_out.push(TimedMidiEvent {
                timing: frame as u32,
                event: MidiEvent::NoteOn {
                    channel: DEFAULT_MIDI_CHANNEL,
                    note: new_note,
                    velocity: DEFAULT_NOTE_ON_VELOCITY,
                },
            });
            self.last_emitted_note = new_note;
        }
    }

    /// Synthesizes all active recursive FM/additive synth layers for the current sample frame.
    fn synthesize_recursive_layers(
        &mut self,
        prog_idx: usize,
        depth: usize,
        inv_sr: f32,
        mx: f32,
        my: f32,
    ) -> (f32, f32) {
        let current_pattern_semi =
            PROGRAM_PATTERNS[prog_idx][self.current_step & PATTERN_STEP_MASK];
        let base_semi = (self.root_midi as f32 - A4_MIDI_NOTE) + current_pattern_semi;
        let base_freq = A4_FREQ_HZ * semitone_ratio(base_semi);

        let mut synth_l = NORMALIZED_MIN;
        let mut synth_r = NORMALIZED_MIN;
        let norm_depth = STEP_PHASE_WRAP / (depth as f32).fast_sqrt();

        for layer in 0..depth {
            let layer_step = (self.current_step.wrapping_mul(layer + 1)) & PATTERN_STEP_MASK;
            let layer_semi = PROGRAM_PATTERNS[prog_idx][layer_step]
                + LAYER_SEMI_OFFSETS[layer.min(MAX_RECURSION_DEPTH - 1)];
            let freq = (base_freq * semitone_ratio(layer_semi - current_pattern_semi))
                .clamp(MIN_VOICE_FREQ_HZ, MAX_VOICE_FREQ_HZ);
            let dt = freq * inv_sr;

            self.layer_mod_phases[layer] = (self.layer_mod_phases[layer]
                + dt * (LAYER_MOD_RATE_BASE + layer as f32 * LAYER_MOD_RATE_STEP))
                .fract();
            let fm_mod = fast_sin_norm(self.layer_mod_phases[layer]) * (my * FM_MOD_DEPTH_SCALE);

            self.layer_phases[layer] = (self.layer_phases[layer] + dt).fract();
            let p = (self.layer_phases[layer] + fm_mod).rem_euclid(STEP_PHASE_WRAP);
            let saw = fast_sin_norm(p) * HARMONIC_1_WEIGHT
                + fast_sin_norm((p * HARMONIC_2_MULT).fract()) * HARMONIC_2_WEIGHT
                + fast_sin_norm((p * HARMONIC_3_MULT).fract()) * HARMONIC_3_WEIGHT
                + fast_sin_norm((p * HARMONIC_4_MULT).fract()) * HARMONIC_4_WEIGHT
                + fast_sin_norm((p * HARMONIC_5_MULT).fract()) * HARMONIC_5_WEIGHT
                + fast_sin_norm((p * HARMONIC_6_MULT).fract()) * HARMONIC_6_WEIGHT
                + fast_sin_norm((p * HARMONIC_8_MULT).fract()) * HARMONIC_8_WEIGHT;
            let sub_sin = fast_sin_norm(self.layer_phases[layer]);
            let voice = (saw * (VOICE_SAW_BASE_MIX + VOICE_SAW_MACRO_X_SCALE * mx)
                + sub_sin * VOICE_SUB_SINE_MIX)
                * self.synth_env;

            let pan = if layer & 1 == 0 {
                -LAYER_BASE_PAN
            } else {
                LAYER_BASE_PAN
            } * (layer as f32 * LAYER_PAN_DEPTH_SCALE);
            synth_l += voice * (CENTER_PAN_WEIGHT - pan) * norm_depth;
            synth_r += voice * (CENTER_PAN_WEIGHT + pan) * norm_depth;
        }

        (synth_l, synth_r)
    }

    /// Synthesizes the recursive kick and metallic hi-hat percussion stem for the current frame.
    fn synthesize_percussion(&mut self, inv_sr: f32) -> f32 {
        let kick_freq = KICK_BASE_FREQ_HZ + KICK_ENV_SWEEP_HZ * self.drum_env * self.drum_env;
        self.drum_phase = (self.drum_phase + kick_freq * inv_sr).fract();
        let kick = fast_sin_norm(self.drum_phase) * self.drum_env * KICK_OUTPUT_GAIN;
        let hat_gate = if self.current_step & 1 == 1 {
            self.synth_env * HAT_ODD_STEP_GAIN
        } else {
            NORMALIZED_MIN
        };
        let hat = fast_sin_norm((self.layer_phases[0] * HAT_HARMONIC_MULT).fract()) * hat_gate;
        kick + hat
    }

    /// Reads the stereo dry input frame `(left, right)`, duplicating mono or defaulting to silence.
    fn read_dry_stereo(in_raw: Option<(&[f32], usize)>, frame: usize) -> (f32, f32) {
        if let Some((raw, ch)) = in_raw {
            let base = frame * ch;
            let l = raw.get(base).copied().unwrap_or(NORMALIZED_MIN);
            let r = raw.get(base + (1.min(ch - 1))).copied().unwrap_or(l);
            (l, r)
        } else {
            (NORMALIZED_MIN, NORMALIZED_MIN)
        }
    }

    /// Processes the 2-pole SVF lowpass filter and cross-coupled stereo dub echo tank.
    fn process_svf_and_echo(
        &mut self,
        (synth_l, synth_r): (f32, f32),
        (dry_l, dry_r): (f32, f32),
        (mx, my): (f32, f32),
        (sr, inv_sr): (f32, f32),
    ) -> [f32; MIN_STEREO_CHANNELS] {
        let cutoff = (SVF_MIN_BASE_CUTOFF_HZ + mx * mx * SVF_MACRO_X_SPAN_HZ)
            .clamp(SVF_CUTOFF_MIN_HZ, sr * SVF_NYQUIST_RATIO);
        let g = fast_tan_for_filter(cutoff, inv_sr);
        let k = (SVF_DAMPING_BASE - SVF_DAMPING_MACRO_Y_SCALE * my)
            .clamp(SVF_DAMPING_MIN, SVF_DAMPING_MAX);
        let a1 = STEP_PHASE_WRAP / (STEP_PHASE_WRAP + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;

        let read_idx = (self.echo_write + ECHO_BUFFER_SIZE - ECHO_DELAY_SAMPLES) & ECHO_BUFFER_MASK;
        let echo_fb = (ECHO_FEEDBACK_BASE + my * ECHO_FEEDBACK_MACRO_Y_SCALE)
            .clamp(NORMALIZED_MIN, ECHO_FEEDBACK_MAX);
        let delayed_l = self.echo_l[read_idx];
        let delayed_r = self.echo_r[read_idx];

        let mut filtered = [NORMALIZED_MIN; MIN_STEREO_CHANNELS];
        for (ch, &in_sig) in [
            synth_l + dry_l * DRY_INPUT_FEED_GAIN + delayed_r * echo_fb,
            synth_r + dry_r * DRY_INPUT_FEED_GAIN + delayed_l * echo_fb,
        ]
        .iter()
        .enumerate()
        {
            let v3 = in_sig - self.svf_ic2[ch];
            let v1 = a1 * self.svf_ic1[ch] + a2 * v3;
            let v2 = self.svf_ic2[ch] + a2 * self.svf_ic1[ch] + a3 * v3;
            self.svf_ic1[ch] = SVF_STATE_UPDATE_MULT * v1 - self.svf_ic1[ch];
            self.svf_ic2[ch] = SVF_STATE_UPDATE_MULT * v2 - self.svf_ic2[ch];
            filtered[ch] = fast_tanh(v2);
        }

        self.echo_l[self.echo_write] = filtered[0];
        self.echo_r[self.echo_write] = filtered[1];
        self.echo_write = (self.echo_write + 1) & ECHO_BUFFER_MASK;
        filtered
    }

    /// Writes master and isolated synth/drum stem samples across all output channels for a frame.
    fn write_frame_outputs(
        out_slice: &mut [f32],
        synth_slice: &mut [f32],
        drums_slice: &mut [f32],
        (base_idx, out_channels): (usize, usize),
        (final_l, final_r): (f32, f32),
        (synth_l, synth_r, drum_out): (f32, f32, f32),
    ) {
        out_slice[base_idx] = final_l;
        synth_slice[base_idx] = synth_l;
        drums_slice[base_idx] = drum_out;
        if out_channels > 1 {
            out_slice[base_idx + 1] = final_r;
            synth_slice[base_idx + 1] = synth_r;
            drums_slice[base_idx + 1] = drum_out;
        }
        for ch in MIN_STEREO_CHANNELS..out_channels {
            out_slice[base_idx + ch] = final_l;
            synth_slice[base_idx + ch] = synth_l;
            drums_slice[base_idx + ch] = drum_out;
        }
    }

    pub(crate) fn process(
        &mut self,
        mut inputs: TonalangNodeInputs,
        outputs: &mut TonalangNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let sr = if context.sample_rate > f64::from(NORMALIZED_MIN) {
            context.sample_rate as f32
        } else {
            self.sample_rate
        };
        let inv_sr = STEP_PHASE_WRAP / sr.max(MIN_SAMPLE_RATE_HZ);

        self.ingest_midi_events(inputs.midi.as_ref().map(|b| b.as_vec()));

        let prog_idx =
            (MissingFloatExt::round(inputs.program.base()) as usize).min(MAX_PROGRAM_INDEX);
        let depth = (inputs.recursion.base().round() as usize)
            .clamp(MIN_RECURSION_DEPTH, MAX_RECURSION_DEPTH);
        let t_scale = inputs
            .time_scale
            .base()
            .clamp(TIME_SCALE_MIN, TIME_SCALE_MAX);
        let bpm = context.transport.bpm.clamp(BPM_MIN, BPM_MAX);
        let steps_per_sec = (bpm / SECONDS_PER_MINUTE) * STEPS_PER_BEAT * t_scale;
        let step_inc = steps_per_sec * inv_sr;

        let out_channels = context.channels.max(MIN_STEREO_CHANNELS);
        let mut out_buf = pool.get_audio_buffer(frames, out_channels);
        let mut synth_buf = pool.get_audio_buffer(frames, out_channels);
        let mut drums_buf = pool.get_audio_buffer(frames, out_channels);
        let mut midi_out_buf = pool.get_midi_buffer();

        if let Some(ref mut b) = inputs.r#in {
            b.bake_gain();
        }
        let in_raw = inputs
            .r#in
            .as_ref()
            .map(|b| (b.as_raw(), b.channels().max(1)));
        let out_slice = out_buf.as_raw_mut();
        let synth_slice = synth_buf.as_raw_mut();
        let drums_slice = drums_buf.as_raw_mut();

        let mut last_cv = NORMALIZED_MIN;

        for frame in 0..frames {
            self.advance_sequencer_step(
                step_inc,
                prog_idx,
                depth,
                frame,
                midi_out_buf.as_vec_mut(),
            );

            let mx = inputs
                .macro_x
                .at(frame)
                .clamp(NORMALIZED_MIN, NORMALIZED_MAX);
            let my = inputs
                .macro_y
                .at(frame)
                .clamp(NORMALIZED_MIN, NORMALIZED_MAX);
            let mix = inputs.mix.at(frame).clamp(NORMALIZED_MIN, NORMALIZED_MAX);
            let gain = inputs.gain.at(frame).clamp(NORMALIZED_MIN, MAX_GAIN);

            self.synth_env *= STEP_PHASE_WRAP - (SYNTH_ENV_DECAY_RATE * inv_sr);
            self.drum_env *= STEP_PHASE_WRAP - (DRUM_ENV_DECAY_RATE * inv_sr);

            let (synth_l, synth_r) =
                self.synthesize_recursive_layers(prog_idx, depth, inv_sr, mx, my);
            let drum_sample = self.synthesize_percussion(inv_sr);
            let (dry_l, dry_r) = Self::read_dry_stereo(in_raw, frame);
            let filtered = self.process_svf_and_echo(
                (synth_l, synth_r),
                (dry_l, dry_r),
                (mx, my),
                (sr, inv_sr),
            );

            let wet_l = (filtered[0] + drum_sample) * gain;
            let wet_r = (filtered[1] + drum_sample) * gain;
            let final_l = dry_l * (NORMALIZED_MAX - mix) + wet_l * mix;
            let final_r = dry_r * (NORMALIZED_MAX - mix) + wet_r * mix;

            Self::write_frame_outputs(
                out_slice,
                synth_slice,
                drums_slice,
                (frame * out_channels, out_channels),
                (final_l, final_r),
                (filtered[0] * gain, filtered[1] * gain, drum_sample * gain),
            );

            last_cv = (self.synth_env * CV_SYNTH_ENV_WEIGHT + self.drum_env * CV_DRUM_ENV_WEIGHT)
                .clamp(NORMALIZED_MIN, NORMALIZED_MAX);
        }

        if let Some(in_buf) = inputs.r#in {
            pool.return_audio_buffer(in_buf);
        }
        if let Some(midi_buf) = inputs.midi {
            pool.return_midi_buffer(midi_buf);
        }
        outputs.set_out(out_buf, pool);
        outputs.set_stem_synth(synth_buf, pool);
        outputs.set_stem_drums(drums_buf, pool);
        outputs.set_midi_out(midi_out_buf, pool);
        outputs.set_cv_out(last_cv, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode, Transport};

    #[test]
    fn test_tonalang_node_generates_audio_and_stems() {
        let mut pool = AudioBufferPool::new();
        let transport = Transport {
            playing: true,
            bpm: 128.0,
            ..Default::default()
        };
        let mut context = ProcessContext::new(DEFAULT_SAMPLE_RATE, 2, 0);
        context.transport = &transport;

        let mut node = TonalangNode::default();
        node.activate(f64::from(DEFAULT_SAMPLE_RATE), 256);

        let batch = DataBatch::new(alloc::vec![
            DataValue::None,
            DataValue::None,
            DataValue::Control(0.0),  // program
            DataValue::Control(3.0),  // recursion ("we have to go deeper")
            DataValue::Control(0.65), // macro_x
            DataValue::Control(0.50), // macro_y
            DataValue::Control(1.0),  // time_scale
            DataValue::Control(1.0),  // mix
            DataValue::Control(0.9),  // gain
        ]);
        let outputs = node
            .process_buffer(batch, 256, &mut pool, &context)
            .into_inner();
        assert_eq!(outputs.len(), 5);
        if let DataValue::Audio(ref out) = outputs[0] {
            let peak = out.as_raw().iter().fold(0.0_f32, |a, &b| a.max(b.abs()));
            assert!(
                peak > 0.01,
                "Expected non-silent recursive Tona output, got {peak}"
            );
        } else {
            panic!("Expected Audio on output 0");
        }
    }

    #[test]
    fn test_tonalang_reset_matches_fresh_instance() {
        let mut pool = AudioBufferPool::new();
        let transport = Transport {
            playing: true,
            bpm: 128.0,
            ..Default::default()
        };
        let mut context = ProcessContext::new(DEFAULT_SAMPLE_RATE, 2, 0);
        context.transport = &transport;

        let mut node = TonalangNode::default();
        let mut fresh = TonalangNode::default();
        node.activate(f64::from(DEFAULT_SAMPLE_RATE), 128);
        fresh.activate(f64::from(DEFAULT_SAMPLE_RATE), 128);

        let make_inputs = || {
            DataBatch::new(alloc::vec![
                DataValue::None,
                DataValue::None,
                DataValue::Control(2.0),
                DataValue::Control(4.0),
                DataValue::Control(0.7),
                DataValue::Control(0.4),
                DataValue::Control(1.5),
                DataValue::Control(1.0),
                DataValue::Control(0.85),
            ])
        };

        for _ in 0..4 {
            let warmup = node.process_buffer(make_inputs(), 128, &mut pool, &context);
            assert_ne!(warmup.into_inner().len(), 0);
        }

        GraphNode::reset(&mut node);

        let out_reset = node
            .process_buffer(make_inputs(), 128, &mut pool, &context)
            .into_inner();
        let out_fresh = fresh
            .process_buffer(make_inputs(), 128, &mut pool, &context)
            .into_inner();

        let (DataValue::Audio(b_reset), DataValue::Audio(b_fresh)) = (&out_reset[0], &out_fresh[0])
        else {
            panic!("Expected audio outputs");
        };
        assert_eq!(b_reset.as_raw(), b_fresh.as_raw());
    }
}
