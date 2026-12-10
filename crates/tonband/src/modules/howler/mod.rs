use alloc::vec::Vec;

use audio_engine_macros::audio_node;

mod voice;
use voice::UnisonVoiceMix;

use crate::{
    data_model::Waveform,
    dsp::{LiteEnvelope, LiteLadder, LiteOscillator, velocity_matrix::VelocityMatrix},
    fast_math::ext::{FastMathExt, MissingFloatExt},
    graph::{AudioBufferPool, ProcessContext},
};

const MAX_UNISON: usize = 8;
/// Minimum VCA gain at lowest non-zero MIDI velocity (`0.15 + 0.85 * vel` -> `8.04 dB` for `0.25..0.90`).
const MIDI_VEL_AMP_FLOOR: f32 = 0.15;
const MIDI_VEL_AMP_SPAN: f32 = 0.85;
/// Subtle musical filter brightness tracking MIDI velocity (`0.60 + 0.40 * vel`).
const MIDI_VEL_CUTOFF_FLOOR: f32 = 0.60;
const MIDI_VEL_CUTOFF_SPAN: f32 = 0.40;
/// Golden ratio for decorrelated unison phase spreading.
const GOLDEN_RATIO_FRACT: f32 = 0.618_034;
/// Maximum phase spread window for unison voices (wider = thicker, too wide = phasy).
const UNISON_PHASE_SPREAD: f32 = 0.35;
const HARMONIC_SECOND_MULT: f32 = 2.0;
const HARMONIC_FOURTH_MULT: f32 = 4.0;
const HARMONIC_GAIN_SCALE: f32 = 0.35;
const MIN_CUTOFF_HZ: f32 = 20.0;
/// Safe 1x Nyquist ceiling (`0.40 * sample_rate`, ~17.6 kHz at 44.1 kHz) so `LiteLadder` `g` never rings near Nyquist.
const MAX_CUTOFF_SR_RATIO: f32 = 0.40;
const MAX_RESONANCE: f32 = 4.0;
/// Per-sample 1-pole time constant (~5 ms) preventing cutoff/resonance zipper clicks on live knob turns.
const FILTER_PARAM_SMOOTH_SEC: f32 = 0.005;
const SMOOTH_SNAP_EPSILON: f32 = 1e-4;

#[derive(Debug)]
#[audio_node]
#[node(
    name = "Howler",
    doc = "docs/modules/howler.md",
    source,
    manual_process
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
    gate(
        Audio,
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        integer,
        doc = "Gate (0.0 - 1.0)"
    ),
    model(
        Control,
        min = 0.0,
        max = 3.0,
        default = 0.0,
        integer,
        doc = "Model (0=Saw, 1=Square, 2=Triangle, 3=Sine)"
    ),
    attack(Control, min = 0.0, max = 10.0, default = 0.01, doc = "Attack"),
    decay(Control, min = 0.0, max = 10.0, default = 0.1, doc = "Decay"),
    color(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        doc = "Color (Waveform / PWM)"
    ),
    timbre(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.5,
        doc = "Timbre (Detune / Extra)"
    ),
    cutoff(
        Audio,
        Control,
        min = 20.0,
        max = 20000.0,
        default = 20000.0,
        unit = "Hz",
        doc = "Cutoff"
    ),
    resonance(Control, min = 0.0, max = 4.0, default = 0.0, doc = "Resonance"),
    unison(Control, min = 1.0, max = 8.0, default = 1.0, integer, doc = "Unison"),
    midi(Midi, doc = "MIDI Input")
)]
#[outputs(out(Audio, required, doc = "Audio Output"))]
pub struct HowlerNode {
    pub freq: f32,
    pub gate: f32,
    pub model: f32,
    pub attack: f32,
    pub decay: f32,
    pub color: f32,
    pub timbre: f32,
    pub cutoff: f32,
    pub resonance: f32,
    pub unison: f32,
    #[parameter(label = "Pitch", min = -48.0, max = 48.0, default = 0.0, unit = "st")]
    pub pitch: f32,
    pub pitch_bend: f32,

    pub oscillators: [LiteOscillator; MAX_UNISON],
    pub sync_phases: [f32; MAX_UNISON],
    pub envelope: LiteEnvelope,
    pub filter: LiteLadder,
    pub filter_r: LiteLadder,
    pub last_gate: bool,
    pub midi_gate: bool,
    pub midi_freq: f32,
    pub midi_velocity: f32,
    pub midi_vel_active: bool,
    pub midi_cutoff: Option<f32>,
    pub midi_resonance: Option<f32>,
    pub last_set_cutoff: f32,
    pub last_set_resonance: f32,
    pub last_port_cutoff: Option<f32>,
    pub last_port_resonance: Option<f32>,
    pub smoothed_freq: f32,
    pub smoothed_cutoff: f32,
    pub smoothed_resonance: f32,
    pub smoothers_initialized: bool,
    pub pending_midi: alloc::boxed::Box<[crate::events::TimedMidiEvent; MAX_PENDING_MIDI]>,
    pub pending_midi_len: usize,
    pub block_midi_scratch: Vec<crate::events::TimedMidiEvent>,
    pub rng: fast_rands::StdRand,
    pub midi_latched_gate: bool,
    pub saved_param_freq: f32,
    pub saved_param_cutoff: f32,
    pub saved_param_resonance: f32,
    /// Optional Scala (`.scl` / `.kbm`) microtuning table applied to MIDI `NoteOn` pitch resolution.
    pub tuning_table: Option<alloc::sync::Arc<crate::tuning::Tuning>>,
}

const MAX_PENDING_MIDI: usize = crate::dsp::sub_block_slicer::MAX_EVENTS_PER_BLOCK;
const DEFAULT_PENDING_MIDI_EVENT: crate::events::TimedMidiEvent = crate::events::TimedMidiEvent {
    timing: 0,
    event: crate::events::MidiEvent::NoteOff {
        channel: 0,
        note: 0,
        velocity: 0.0,
    },
};

/// Scale mapping a raw `u32` random draw onto the `[0.0, 1.0]` phase range.
const U32_TO_UNIT_SCALE: f32 = 4_294_967_295.0;
/// Deterministic PRNG seed used by [`HowlerNode`] on construction and [`HowlerNode::reset_impl`].
pub const HOWLER_DEFAULT_RNG_SEED: u64 = 0x484F_574C_4552_5344;

/// Builds the unison oscillator bank with randomized start phases drawn from
/// `rng`, as used on construction and reset.
fn randomized_oscillators(rng: &mut fast_rands::StdRand) -> [LiteOscillator; MAX_UNISON] {
    use fast_rands::Rand;
    core::array::from_fn(|_| LiteOscillator {
        phase: (rng.next() as u32) as f32 / U32_TO_UNIT_SCALE,
        ..Default::default()
    })
}

impl Default for HowlerNode {
    fn default() -> Self {
        let mut rng = fast_rands::StdRand::with_seed(HOWLER_DEFAULT_RNG_SEED);
        Self {
            freq: 110.0,
            gate: 0.0,
            model: 0.0,
            attack: 0.01,
            decay: 0.1,
            color: 0.5,
            timbre: 0.5,
            cutoff: 20000.0,
            resonance: 0.0,
            unison: 1.0,
            pitch: 0.0,
            pitch_bend: 0.0,
            oscillators: randomized_oscillators(&mut rng),
            sync_phases: [0.0; MAX_UNISON],
            envelope: LiteEnvelope::default(),
            filter: LiteLadder::default(),
            filter_r: LiteLadder::default(),
            last_gate: false,
            midi_gate: false,
            midi_freq: 0.0,
            midi_velocity: 1.0,
            midi_vel_active: false,
            midi_cutoff: None,
            midi_resonance: None,
            last_set_cutoff: 20000.0,
            last_set_resonance: 0.0,
            last_port_cutoff: None,
            last_port_resonance: None,
            smoothed_freq: 110.0,
            smoothed_cutoff: 20000.0,
            smoothed_resonance: 0.0,
            smoothers_initialized: false,
            pending_midi: alloc::boxed::Box::new([DEFAULT_PENDING_MIDI_EVENT; MAX_PENDING_MIDI]),
            pending_midi_len: 0,
            block_midi_scratch: Vec::with_capacity(MAX_PENDING_MIDI),
            rng,
            midi_latched_gate: false,
            saved_param_freq: 110.0,
            saved_param_cutoff: 20000.0,
            saved_param_resonance: 0.0,
            tuning_table: None,
        }
    }
}

const MAX_CUTOFF_HZ: f32 = 20_000.0;
const MAX_PITCH_OFFSET_ST: f32 = 48.0;
const PITCH_BEND_SEMITONE_SPAN: f32 = 2.0;
const CC_CUTOFF_CONTROLLER: u8 = 74;
const CC_RESONANCE_CONTROLLER: u8 = 71;
const CC_CUTOFF_SPAN_RATIO: f32 = 1_000.0;
const PARAM_PITCH: &str = "pitch";
const PARAM_PITCH_OFFSET: &str = "pitch_offset";
const PARAM_PITCH_SEMITONES: &str = "pitch_semitones";
const PWM_BASE_DUTY: f32 = 0.08;
const PWM_COLOR_SPAN: f32 = 0.84;
const PWM_UNISON_SPREAD: f32 = 0.14;
const PWM_MIN_DUTY: f32 = 0.05;
const PWM_MAX_DUTY: f32 = 0.95;
const SYNC_TIMBRE_SCALE: f32 = 3.0;
const SYNC_COLOR_SCALE: f32 = 2.0;
const NYQUIST_FREQ_RATIO: f32 = 0.48;
/// Normalized frequency `f0 / sr` below which `TriSync` runs at full hard-sync depth (~530 Hz @ 44.1k).
const TRI_SYNC_FULL_PHASE_INC: f32 = 0.012;
/// Normalized frequency `f0 / sr` where hard-sync blends smoothly to bandlimited harmonics (~970 Hz @ 44.1k).
const TRI_SYNC_FADE_END_PHASE_INC: f32 = 0.022;
/// Normalized `2 * f0 / sr` frequency where the high-register `TriSync` 2nd harmonic begins tapering to zero.
const TRI_SYNC_HARM_TAPER_START: f32 = 0.34;
/// Safe upper limit for `f0 / sr` used to preserve bandlimited harmonic brightness in `TriSync`.
const TRI_SYNC_HARM_NYQUIST_CEIL: f32 = 0.42;
/// Subtle second-harmonic blend added when `TriSync` crossfades out of hard-sync at high notes.
const TRI_SYNC_SAFE_HARM_GAIN: f32 = 0.18;
const INV_TAU: f32 = 1.0 / core::f32::consts::TAU;

impl HowlerNode {
    /// Dedicated MIDI input port index placed immediately after the 10 static CV/control inputs (`0..=9`).
    pub const MIDI_IN_PORT: usize = 10;

    /// Restores oscillator phases, PRNG seed, envelope, filters, and MIDI gate/CC state while keeping parameters.
    pub fn reset_impl(&mut self) {
        self.rng = fast_rands::StdRand::with_seed(HOWLER_DEFAULT_RNG_SEED);
        self.oscillators = randomized_oscillators(&mut self.rng);
        self.sync_phases = [0.0; MAX_UNISON];
        self.envelope = LiteEnvelope::default();
        self.filter.reset();
        self.filter_r.reset();
        self.last_gate = false;
        self.midi_gate = false;
        self.midi_velocity = 1.0;
        self.midi_vel_active = false;
        let had_midi_freq = self.midi_freq > 0.0;
        self.midi_freq = 0.0;
        if self.midi_latched_gate {
            self.gate = 0.0;
            self.midi_latched_gate = false;
        }
        if had_midi_freq {
            self.freq = self.saved_param_freq;
        }
        if self.midi_cutoff.take().is_some() {
            self.cutoff = self.saved_param_cutoff;
        }
        if self.midi_resonance.take().is_some() {
            self.resonance = self.saved_param_resonance;
        }
        self.last_set_cutoff = self.cutoff;
        self.last_set_resonance = self.resonance;
        self.last_port_cutoff = None;
        self.last_port_resonance = None;
        self.pitch_bend = 0.0;
        self.pending_midi_len = 0;
        self.block_midi_scratch.clear();
        self.smoothed_freq = self.freq;
        self.smoothed_cutoff = self.cutoff;
        self.smoothed_resonance = self.resonance;
        self.smoothers_initialized = false;
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        if let Some(v) = value.as_control().filter(|v| v.is_finite()) {
            match name {
                "gate" => {
                    self.gate = v;
                    self.midi_latched_gate = false;
                    if v > 0.5 {
                        self.midi_vel_active = false;
                        self.midi_velocity = 1.0;
                    }
                }
                "freq" | "frequency" => {
                    self.freq = v;
                    self.saved_param_freq = v;
                    self.midi_freq = 0.0;
                }
                "cutoff" => {
                    self.cutoff = v;
                    self.saved_param_cutoff = v;
                    self.midi_cutoff = None;
                }
                "resonance" => {
                    self.resonance = v;
                    self.saved_param_resonance = v;
                    self.midi_resonance = None;
                }
                PARAM_PITCH | PARAM_PITCH_OFFSET | PARAM_PITCH_SEMITONES => {
                    self.pitch = v.clamp(-MAX_PITCH_OFFSET_ST, MAX_PITCH_OFFSET_ST);
                }
                _ => {}
            }
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        match name {
            PARAM_PITCH | PARAM_PITCH_OFFSET | PARAM_PITCH_SEMITONES => {
                Some(crate::graph::DataValue::Control(self.pitch))
            }
            _ => None,
        }
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        if self.envelope.is_idle() { 0 } else { 1 }
    }
    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }
    fn push_pending_midi(&mut self, event: crate::events::TimedMidiEvent) {
        if self.pending_midi_len >= MAX_PENDING_MIDI {
            crate::logging::warn!(
                "HowlerNode: pending_midi buffer full, clamping burst (preserving releases)"
            );
        }
        crate::dsp::sub_block_slicer::push_clamped_event_preserving_releases(
            &mut *self.pending_midi,
            &mut self.pending_midi_len,
            event,
        );
    }
    fn push_block_midi_event(
        block_midi: &mut Vec<crate::events::TimedMidiEvent>,
        event: crate::events::TimedMidiEvent,
    ) {
        if block_midi.len() < MAX_PENDING_MIDI {
            block_midi.push(event);
        } else {
            crate::logging::warn!(
                "HowlerNode: block MIDI limit exceeded, clamping burst (preserving releases)"
            );
            let mut len = block_midi.len();
            crate::dsp::sub_block_slicer::push_clamped_event_preserving_releases(
                block_midi.as_mut_slice(),
                &mut len,
                event,
            );
        }
    }
    const fn release_midi_gate(&mut self) {
        self.gate = 0.0;
        self.midi_gate = false;
        self.midi_latched_gate = false;
        self.envelope.release();
        self.last_gate = false;
    }
    fn apply_midi_event(&mut self, midi_event: crate::events::MidiEvent) {
        match midi_event {
            crate::events::MidiEvent::NoteOn { note, velocity, .. } => {
                if velocity.is_finite() && velocity > 0.0 {
                    let f = self
                        .tuning_table
                        .as_ref()
                        .map(|t| t.note_to_freq(note))
                        .filter(|&hz| hz > 0.0)
                        .unwrap_or_else(|| crate::fast_math::midi_note_to_freq(note));
                    if !self.midi_latched_gate && self.midi_freq <= 0.0 {
                        self.saved_param_freq = self.freq;
                    }
                    self.freq = f;
                    self.midi_freq = f;
                    self.midi_velocity = VelocityMatrix::normalize_midi_velocity(velocity);
                    self.midi_vel_active = true;
                    self.gate = 1.0;
                    self.midi_gate = true;
                    self.midi_latched_gate = true;
                    if self.envelope.current_level <= 1.0e-4 {
                        let phase_spread = UNISON_PHASE_SPREAD * self.timbre;
                        for (u, osc) in self.oscillators.iter_mut().enumerate().take(MAX_UNISON) {
                            osc.phase = crate::fast_math::fract_f32(u as f32 * GOLDEN_RATIO_FRACT)
                                * phase_spread;
                        }
                    }
                    self.envelope.retrigger();
                    self.last_gate = true;
                } else {
                    self.release_midi_gate();
                }
            }
            crate::events::MidiEvent::NoteOff { .. } => {
                self.release_midi_gate();
            }
            crate::events::MidiEvent::PitchBend { value, .. } => {
                if value.is_finite() {
                    self.pitch_bend = value.clamp(-1.0, 1.0);
                }
            }
            crate::events::MidiEvent::ControlChange {
                controller, value, ..
            } if value.is_finite() => {
                if controller == CC_CUTOFF_CONTROLLER {
                    let hz = (MIN_CUTOFF_HZ
                        * libm::powf(CC_CUTOFF_SPAN_RATIO, value.clamp(0.0, 1.0)))
                    .clamp(MIN_CUTOFF_HZ, MAX_CUTOFF_HZ);
                    if self.midi_cutoff.is_none() {
                        self.saved_param_cutoff = self.cutoff;
                    }
                    self.cutoff = hz;
                    self.last_set_cutoff = hz;
                    self.midi_cutoff = Some(hz);
                } else if controller == CC_RESONANCE_CONTROLLER {
                    let res = (value.clamp(0.0, 1.0) * MAX_RESONANCE).clamp(0.0, MAX_RESONANCE);
                    if self.midi_resonance.is_none() {
                        self.saved_param_resonance = self.resonance;
                    }
                    self.resonance = res;
                    self.last_set_resonance = res;
                    self.midi_resonance = Some(res);
                } else if matches!(
                    controller,
                    crate::dsp::sub_block_slicer::MIDI_CC_ALL_SOUND_OFF
                        | crate::dsp::sub_block_slicer::MIDI_CC_ALL_NOTES_OFF
                ) {
                    self.release_midi_gate();
                }
            }
            _ => {}
        }
    }
    pub fn handle_midi_event_impl(&mut self, event: crate::events::TimedMidiEvent) {
        if event.timing == 0 {
            self.apply_midi_event(event.event);
        } else {
            self.push_pending_midi(event);
        }
    }
    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::HardStop => {
                self.gate = 0.0;
                self.midi_gate = false;
                self.midi_latched_gate = false;
                self.midi_vel_active = false;
                self.midi_velocity = 1.0;
                self.last_gate = false;
                self.envelope.state = crate::dsp::EnvelopeState::Idle;
                self.envelope.current_level = 0.0;
            }
            crate::graph::GraphMessage::TriggerNote { note, velocity } => {
                self.apply_midi_event(crate::events::MidiEvent::NoteOn {
                    channel: 0,
                    note,
                    velocity,
                });
            }
            crate::graph::GraphMessage::MidiEvent(events) => {
                use crate::buffer_pool::Poolable;
                for ev in &events {
                    self.handle_midi_event_impl(*ev);
                }
                crate::events::TimedMidiEvent::return_to_global(events);
            }
            crate::graph::GraphMessage::SetBypass(_) => {}
            crate::graph::GraphMessage::LoadScl { data } => {
                crate::modules::tuning_helpers::apply_load_scl(&mut self.tuning_table, &data);
            }
            crate::graph::GraphMessage::LoadKbm { data } => {
                crate::modules::tuning_helpers::apply_load_kbm(&mut self.tuning_table, &data);
            }
            other => {
                crate::logging::debug!("[HowlerNode] Ignoring message: {other:?}");
            }
        }
    }
    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }
    fn sync_control_inputs(&mut self, inputs: &HowlerNodeInputs<'_>, sample_rate: f32) -> f32 {
        if inputs.freq.is_constant() {
            let base_freq = inputs.freq.base();
            if base_freq.is_finite()
                && base_freq > 10.0
                && MissingFloatExt::abs(base_freq - 110.0) > 1e-4
            {
                self.freq = base_freq;
            } else if self.midi_freq > 10.0 {
                self.freq = self.midi_freq;
            } else if base_freq.is_finite() {
                self.freq = base_freq.max(20.0);
            }
        }
        if inputs.gate.is_constant() && !self.midi_gate {
            let base_gate = inputs.gate.base();
            if base_gate.is_finite() {
                self.gate = base_gate;
            }
        }
        let raw_gate0 = inputs.gate.at(0);
        let gate0 = if raw_gate0.is_finite() {
            raw_gate0
        } else {
            0.0
        };
        let eff_gate = if self.midi_gate {
            1.0_f32.max(gate0)
        } else if inputs.gate.is_constant() {
            self.gate
        } else {
            gate0
        };
        self.model = inputs.model.base();
        self.attack = inputs.attack.base();
        self.decay = inputs.decay.base();
        self.color = inputs.color.base();
        self.timbre = inputs.timbre.base();
        if let Some(mc) = self.midi_cutoff {
            self.cutoff = mc;
        } else if inputs.cutoff.is_constant() {
            self.cutoff = inputs.cutoff.base();
        }
        self.resonance = self
            .midi_resonance
            .unwrap_or_else(|| inputs.resonance.base());
        self.last_set_cutoff = self.cutoff;
        self.last_set_resonance = self.resonance;
        self.unison = inputs.unison.base().clamp(1.0, MAX_UNISON as f32);

        let gate_on = eff_gate > 0.5;
        if eff_gate > 0.0 || self.envelope.current_level > 0.0 {
            crate::logging::debug!(
                "HOWLER PROCESS: gate={}, gate_on={}, env_level={:?}, state={:?}",
                eff_gate,
                gate_on,
                self.envelope.current_level,
                self.envelope.state
            );
        }
        if gate_on && !self.last_gate {
            let was_idle = self.envelope.current_level <= 1e-4;
            // Retrigger from the current level so a note that re-fires while the previous
            // decay/release tail is still audible never snaps to zero (one-sample click).
            self.envelope.retrigger();
            if was_idle {
                let phase_spread = UNISON_PHASE_SPREAD * self.timbre;
                for (u, osc) in self.oscillators.iter_mut().enumerate().take(MAX_UNISON) {
                    osc.phase =
                        crate::fast_math::fract_f32(u as f32 * GOLDEN_RATIO_FRACT) * phase_spread;
                }
            }
        } else if !gate_on && self.last_gate {
            self.envelope.release();
        }
        self.last_gate = gate_on;

        self.envelope.set_params(
            self.attack.max(0.001),
            self.decay.max(0.001),
            0.8,
            self.decay.max(0.001),
            sample_rate,
        );
        if self.midi_freq > 10.0 && MissingFloatExt::abs(self.freq - 110.0) <= 1e-4 {
            self.midi_freq
        } else {
            self.freq.max(20.0)
        }
    }

    #[must_use]
    fn resolve_param_input<'a>(
        inputs: &'a crate::graph::DataBatch,
        ctx: &'a ProcessContext<'a>,
        port_idx: usize,
        param_idx: u32,
        fallback: f32,
        (min_val, max_val): (f32, f32),
        has_audio: bool,
    ) -> crate::graph::Param<'a> {
        use crate::graph::{DataValue, Param};
        let safe_fallback = if fallback.is_finite() { fallback } else { 0.0 };
        let slot = inputs.get(port_idx);
        if has_audio && let Some(buf) = slot.and_then(DataValue::as_audio) {
            return Param::from_audio_buffer(buf);
        }
        if let Some(v) = slot
            .and_then(DataValue::as_control)
            .filter(|v| v.is_finite())
        {
            return Param::constant(v);
        }
        if let Some(slice) = ctx.param_slice(param_idx) {
            return Param::modulated(slice, safe_fallback, min_val, max_val);
        }
        Param::constant(safe_fallback)
    }

    fn collect_block_midi(
        &mut self,
        port_events: &[crate::events::TimedMidiEvent],
        frames: usize,
        block_midi: &mut Vec<crate::events::TimedMidiEvent>,
    ) {
        let frames_u32 = frames as u32;
        block_midi.clear();

        let prev_len = self.pending_midi_len;
        let mut deferred_len = 0usize;
        for read_idx in 0..prev_len {
            let ev = self.pending_midi[read_idx];
            if ev.timing < frames_u32 {
                Self::push_block_midi_event(block_midi, ev);
            } else {
                let mut shifted = ev;
                shifted.timing = shifted.timing.saturating_sub(frames_u32);
                self.pending_midi[deferred_len] = shifted;
                deferred_len += 1;
            }
        }
        self.pending_midi_len = deferred_len;

        for &ev in port_events {
            if ev.timing < frames_u32 {
                Self::push_block_midi_event(block_midi, ev);
            } else {
                let mut shifted = ev;
                shifted.timing = shifted.timing.saturating_sub(frames_u32);
                self.push_pending_midi(shifted);
            }
        }
        crate::dsp::sub_block_slicer::sort_midi_events_in_place(block_midi, frames);
    }

    fn invalidate_midi_overrides(&mut self, inputs: &crate::graph::DataBatch) -> bool {
        use crate::graph::DataValue;
        if MissingFloatExt::abs(self.cutoff - self.last_set_cutoff) > 1e-5 {
            self.midi_cutoff = None;
        }
        if MissingFloatExt::abs(self.resonance - self.last_set_resonance) > 1e-5 {
            self.midi_resonance = None;
        }
        let cutoff_has_audio = inputs.get(7).and_then(DataValue::as_audio).is_some();
        if cutoff_has_audio {
            self.last_port_cutoff = None;
        } else if let Some(v) = inputs
            .get(7)
            .and_then(DataValue::as_control)
            .filter(|v| v.is_finite())
        {
            if self
                .last_port_cutoff
                .is_none_or(|prev| MissingFloatExt::abs(prev - v) > 1e-5)
            {
                self.midi_cutoff = None;
                self.last_port_cutoff = Some(v);
            }
        } else {
            self.last_port_cutoff = None;
        }
        if let Some(v) = inputs
            .get(8)
            .and_then(DataValue::as_control)
            .filter(|v| v.is_finite())
        {
            if self
                .last_port_resonance
                .is_none_or(|prev| MissingFloatExt::abs(prev - v) > 1e-5)
            {
                self.midi_resonance = None;
                self.last_port_resonance = Some(v);
            }
        } else {
            self.last_port_resonance = None;
        }
        cutoff_has_audio
    }

    pub fn process_buffer_impl(
        &mut self,
        mut inputs: crate::graph::DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> crate::graph::DataBatch {
        let saved_params = self.param_snapshot();
        let cutoff_has_audio = self.invalidate_midi_overrides(&inputs);

        let mut block_midi = core::mem::take(&mut self.block_midi_scratch);
        let midi_buf = inputs.take_midi(Self::MIDI_IN_PORT, pool);
        let port_slice = midi_buf.as_ref().map_or(&[][..], |b| b.as_vec());
        self.collect_block_midi(port_slice, frames, &mut block_midi);
        if let Some(buf) = midi_buf {
            pool.return_midi_buffer(buf);
        }

        let midi_slice = block_midi.as_slice();
        let mut midi_cursor = 0usize;
        while midi_cursor < midi_slice.len() && midi_slice[midi_cursor].timing == 0 {
            self.apply_midi_event(midi_slice[midi_cursor].event);
            midi_cursor += 1;
        }

        let node_inputs = HowlerNodeInputs {
            freq: Self::resolve_param_input(&inputs, ctx, 0, 0, self.freq, (0.0, 20_000.0), true),
            gate: Self::resolve_param_input(&inputs, ctx, 1, 1, self.gate, (0.0, 1.0), true),
            model: Self::resolve_param_input(&inputs, ctx, 2, 2, self.model, (0.0, 3.0), false),
            attack: Self::resolve_param_input(&inputs, ctx, 3, 3, self.attack, (0.0, 10.0), false),
            decay: Self::resolve_param_input(&inputs, ctx, 4, 4, self.decay, (0.0, 10.0), false),
            color: Self::resolve_param_input(&inputs, ctx, 5, 5, self.color, (0.0, 1.0), false),
            timbre: Self::resolve_param_input(&inputs, ctx, 6, 6, self.timbre, (0.0, 1.0), false),
            cutoff: Self::resolve_param_input(
                &inputs,
                ctx,
                7,
                7,
                self.cutoff,
                (20.0, 20_000.0),
                true,
            ),
            resonance: Self::resolve_param_input(
                &inputs,
                ctx,
                8,
                8,
                self.resonance,
                (0.0, MAX_RESONANCE),
                false,
            ),
            unison: Self::resolve_param_input(
                &inputs,
                ctx,
                9,
                9,
                self.unison,
                (1.0, MAX_UNISON as f32),
                false,
            ),
            midi: None,
            _marker: core::marker::PhantomData,
        };
        let mut output_batch = self.create_output_batch(pool);
        let mut node_outputs = HowlerNodeOutputsWriter {
            batch: &mut output_batch,
            port_0_idx: 0,
        };
        self.process(
            node_inputs,
            &mut node_outputs,
            (frames, cutoff_has_audio),
            &midi_slice[midi_cursor..],
            pool,
            ctx,
        );
        block_midi.clear();
        self.block_midi_scratch = block_midi;
        for &(idx, _) in ctx.parameters {
            if let Some(&saved) = saved_params.get(idx) {
                self.set_parameter_fast(idx as u32, saved);
            }
        }
        self.last_set_cutoff = self.cutoff;
        self.last_set_resonance = self.resonance;
        inputs.return_to_pool(pool);
        output_batch
    }

    #[inline]
    fn step_filter_smoothers(
        &mut self,
        inputs: &HowlerNodeInputs<'_>,
        context: &ProcessContext<'_>,
        frame_idx: usize,
        cutoff_has_audio: bool,
        (max_cutoff, target_res, smooth_alpha): (f32, f32, f32),
    ) {
        let raw_cutoff = if cutoff_has_audio {
            inputs.cutoff.at(frame_idx)
        } else if let Some(mc) = self.midi_cutoff {
            if let Some(mod_slice) = context.param_slice(7) {
                let delta = mod_slice
                    .get(frame_idx)
                    .copied()
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.0);
                (mc + delta).clamp(MIN_CUTOFF_HZ, MAX_CUTOFF_HZ)
            } else {
                mc
            }
        } else {
            inputs.cutoff.at(frame_idx)
        };
        let base_cutoff = if raw_cutoff.is_finite() {
            raw_cutoff
        } else {
            self.cutoff
        };
        let target_cutoff = base_cutoff.clamp(MIN_CUTOFF_HZ, max_cutoff);
        if MissingFloatExt::abs(target_cutoff - self.smoothed_cutoff) <= SMOOTH_SNAP_EPSILON {
            self.smoothed_cutoff = target_cutoff;
        } else {
            self.smoothed_cutoff += smooth_alpha * (target_cutoff - self.smoothed_cutoff);
        }
        if MissingFloatExt::abs(target_res - self.smoothed_resonance) <= SMOOTH_SNAP_EPSILON {
            self.smoothed_resonance = target_res;
        } else {
            self.smoothed_resonance += smooth_alpha * (target_res - self.smoothed_resonance);
        }
    }

    fn process(
        &mut self,
        inputs: HowlerNodeInputs,
        outputs: &mut HowlerNodeOutputsWriter,
        (frames, cutoff_has_audio): (usize, bool),
        midi_slice: &[crate::events::TimedMidiEvent],
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;
        let sample_rate = crate::fast_math::sample_rate_f32_or(context.sample_rate, 1.0);
        let mut midi_cursor = 0usize;
        let mut fallback_freq = self.sync_control_inputs(&inputs, sample_rate);

        let mut out_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let out_raw = out_buf.as_raw_mut();

        let model_idx = (self.model.fast_round() as i32).clamp(0, 3);
        let waveform = match model_idx {
            1 => Waveform::Square,
            2 => Waveform::Triangle,
            3 => Waveform::Sine,
            _ => Waveform::Saw,
        };

        let unison_count = self.unison.clamp(1.0, MAX_UNISON as f32).fast_floor() as usize;
        let timbre_clamped = self.timbre.clamp(0.0, 1.0);
        let color_clamped = self.color.clamp(0.0, 1.0);
        let unison_mix = UnisonVoiceMix::build(unison_count, timbre_clamped);
        let mut target_res = self.resonance.clamp(0.0, MAX_RESONANCE);
        let color_sq = color_clamped * color_clamped;
        let drive = 1.12 * color_sq * color_clamped + 2.88 * color_sq;

        let inv_sample_rate = 1.0 / sample_rate;
        let max_cutoff = (sample_rate * MAX_CUTOFF_SR_RATIO).max(MIN_CUTOFF_HZ);
        if !self.smoothers_initialized {
            let raw_init = if cutoff_has_audio {
                inputs.cutoff.at(0)
            } else {
                self.midi_cutoff.unwrap_or_else(|| inputs.cutoff.at(0))
            };
            let init_cutoff = if raw_init.is_finite() {
                raw_init
            } else {
                self.cutoff
            };
            self.smoothed_freq = fallback_freq.clamp(1.0, sample_rate * NYQUIST_FREQ_RATIO);
            self.smoothed_cutoff = init_cutoff.clamp(MIN_CUTOFF_HZ, max_cutoff);
            self.smoothed_resonance = target_res;
            self.smoothers_initialized = true;
        }
        let smooth_alpha =
            (1.0 - (-1.0 / (FILTER_PARAM_SMOOTH_SEC * sample_rate)).fast_exp()).clamp(0.0005, 1.0);
        let (mut prev_cutoff_bits, mut cached_g, mut cached_filter_factor) = (u32::MAX, 0.0, 1.0);

        for i in 0..frames {
            while midi_cursor < midi_slice.len() && (midi_slice[midi_cursor].timing as usize) <= i {
                self.apply_midi_event(midi_slice[midi_cursor].event);
                midi_cursor += 1;
                self.envelope.set_params(
                    self.attack.max(0.001),
                    self.decay.max(0.001),
                    0.8,
                    self.decay.max(0.001),
                    sample_rate,
                );
                target_res = self.resonance.clamp(0.0, MAX_RESONANCE);
                fallback_freq = self.freq.max(20.0);
            }
            let env_val = self.envelope.process();
            self.step_filter_smoothers(
                &inputs,
                context,
                i,
                cutoff_has_audio,
                (max_cutoff, target_res, smooth_alpha),
            );
            let raw_freq = inputs.freq.at(i);
            let target_freq = if raw_freq.is_finite()
                && raw_freq > 10.0
                && MissingFloatExt::abs(raw_freq - 110.0) > 1e-4
            {
                raw_freq
            } else {
                fallback_freq
            }
            .clamp(1.0, sample_rate * NYQUIST_FREQ_RATIO);
            if env_val <= 0.0 {
                self.smoothed_freq = target_freq;
                continue;
            }
            if inputs.freq.is_constant() {
                if MissingFloatExt::abs(target_freq - self.smoothed_freq) <= SMOOTH_SNAP_EPSILON {
                    self.smoothed_freq = target_freq;
                } else {
                    self.smoothed_freq += smooth_alpha * (target_freq - self.smoothed_freq);
                }
            } else {
                self.smoothed_freq = target_freq;
            }
            let mut current_freq = self.smoothed_freq;
            let pitch_st = self.pitch + self.pitch_bend * PITCH_BEND_SEMITONE_SPAN;
            if pitch_st.is_finite() && MissingFloatExt::abs(pitch_st) > 1e-5 {
                current_freq *= crate::fast_math::semitone_ratio(pitch_st);
            }
            current_freq = current_freq.clamp(1.0, sample_rate * NYQUIST_FREQ_RATIO);

            let (vca_vel_gain, cutoff_vel_scale) = if self.midi_vel_active {
                let v = self.midi_velocity.clamp(0.0, 1.0);
                (
                    MIDI_VEL_AMP_FLOOR + MIDI_VEL_AMP_SPAN * v,
                    MIDI_VEL_CUTOFF_FLOOR + MIDI_VEL_CUTOFF_SPAN * v,
                )
            } else {
                (1.0, 1.0)
            };
            let cutoff_clamped =
                (self.smoothed_cutoff * cutoff_vel_scale).clamp(MIN_CUTOFF_HZ, max_cutoff);
            if unison_mix.count > 1 && channels >= 2 {
                const FORMANT_SPREAD_BASE: f32 = 0.055;
                const FORMANT_SPREAD_TIMBRE: f32 = 0.065;

                let mut mixed_l = 0.0_f32;
                let mut mixed_r = 0.0_f32;
                for (u, osc) in self
                    .oscillators
                    .iter_mut()
                    .enumerate()
                    .take(unison_mix.count)
                {
                    let phase_inc = (current_freq * unison_mix.freq_ratios[u]) * inv_sample_rate;
                    let sample = Self::synthesize_voice_model_sample(
                        osc,
                        &mut self.sync_phases[u],
                        u,
                        phase_inc,
                        model_idx,
                        waveform,
                        (color_clamped, timbre_clamped),
                    );
                    mixed_l += sample * unison_mix.gain_l[u];
                    mixed_r += sample * unison_mix.gain_r[u];
                }
                let driven_l = mixed_l * env_val;
                let driven_r = mixed_r * env_val;

                let spread = FORMANT_SPREAD_BASE + FORMANT_SPREAD_TIMBRE * timbre_clamped;
                let cut_l = (cutoff_clamped * (1.0 - spread)).clamp(MIN_CUTOFF_HZ, max_cutoff);
                let cut_r = (cutoff_clamped * (1.0 + spread)).clamp(MIN_CUTOFF_HZ, max_cutoff);
                let g_l = crate::fast_math::fast_tan_for_filter(cut_l, inv_sample_rate);
                let f_l = 1.0 / (1.0 + g_l);
                let g_r = crate::fast_math::fast_tan_for_filter(cut_r, inv_sample_rate);
                let f_r = 1.0 / (1.0 + g_r);

                let filt_l =
                    self.filter
                        .process_sample(driven_l, g_l, self.smoothed_resonance, f_l, drive);
                let filt_r = self.filter_r.process_sample(
                    driven_r,
                    g_r,
                    self.smoothed_resonance,
                    f_r,
                    drive,
                );
                let clean_l = if filt_l.is_finite() {
                    filt_l * vca_vel_gain
                } else {
                    self.filter.reset();
                    0.0
                };
                let clean_r = if filt_r.is_finite() {
                    filt_r * vca_vel_gain
                } else {
                    self.filter_r.reset();
                    0.0
                };
                out_raw[i * channels] = clean_l;
                out_raw[i * channels + 1] = clean_r;
                for ch in 2..channels {
                    out_raw[i * channels + ch] = f32::midpoint(clean_l, clean_r);
                }
            } else {
                let mut mixed_osc = 0.0;
                for (u, osc) in self
                    .oscillators
                    .iter_mut()
                    .enumerate()
                    .take(unison_mix.count)
                {
                    let phase_inc = (current_freq * unison_mix.freq_ratios[u]) * inv_sample_rate;
                    mixed_osc += Self::synthesize_voice_model_sample(
                        osc,
                        &mut self.sync_phases[u],
                        u,
                        phase_inc,
                        model_idx,
                        waveform,
                        (color_clamped, timbre_clamped),
                    ) * unison_mix.mono_weights[u];
                }
                let driven_osc = mixed_osc * unison_mix.mono_norm * env_val;
                let cutoff_bits = cutoff_clamped.to_bits();
                if cutoff_bits != prev_cutoff_bits {
                    prev_cutoff_bits = cutoff_bits;
                    cached_g =
                        crate::fast_math::fast_tan_for_filter(cutoff_clamped, inv_sample_rate);
                    cached_filter_factor = 1.0 / (1.0 + cached_g);
                }
                let filtered = self.filter.process_sample(
                    driven_osc,
                    cached_g,
                    self.smoothed_resonance,
                    cached_filter_factor,
                    drive,
                );
                let clean_out = if filtered.is_finite() {
                    filtered * vca_vel_gain
                } else {
                    self.filter.reset();
                    0.0
                };
                for ch in 0..channels {
                    out_raw[i * channels + ch] = clean_out;
                }
            }
        }
        outputs.set_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests;
