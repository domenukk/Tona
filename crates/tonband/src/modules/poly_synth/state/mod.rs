use alloc::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{
    patch::PolySynthPatch,
    voices::{PolySynthFilterType, oscillator_voice::UnisonMode},
};
use crate::{
    dsp::velocity_matrix::VelocityMatrix,
    graph::{DataValue, param::ListedRange},
};

/// Parameter name of the per-voice pitch vibrato rate (Hz).
pub const PARAM_VIBRATO_RATE: &str = "vibrato_rate";
/// Parameter name of the per-voice pitch vibrato depth (semitones).
pub const PARAM_VIBRATO_DEPTH: &str = "vibrato_depth";
/// Parameter name of the vibrato fade-in time after note onset (seconds).
pub const PARAM_VIBRATO_DELAY: &str = "vibrato_delay";
/// Parameter name of the amp-decay keyboard tracking exponent.
pub const PARAM_DECAY_KEYTRACK: &str = "decay_keytrack";
/// Parameter name of per-voice deterministic analog component slop (`0.0..=1.0`).
pub const PARAM_SLOP: &str = "slop";
/// Parameter name of `PolyBLEP` hard oscillator sync amount (`0.0..=1.0`).
pub const PARAM_OSC_SYNC: &str = "osc_sync";
/// Parameter name of linear sinusoidal cross-modulation FM depth (`0.0..=1.0`).
pub const PARAM_FM_AMOUNT: &str = "fm_amount";
/// Parameter name of the unison voicing mode (`0` = vintage ensemble, `1` = festival supersaw).
pub const PARAM_UNISON_MODE: &str = "unison_mode";
/// Parameter name of the amplitude AHDSR hold stage time (seconds).
pub const PARAM_HOLD: &str = "hold";
/// Parameter name of the filter AHDSR hold stage time (seconds).
pub const PARAM_FILTER_HOLD: &str = "filter_hold";
/// Maximum supported AHDSR hold stage time in seconds (`10.0 s`).
pub const MAX_HOLD_SECS: f32 = 10.0;
/// Fastest supported vibrato rate.
pub const MAX_VIBRATO_RATE_HZ: f32 = 12.0;
/// Deepest supported vibrato (peak deviation).
pub const MAX_VIBRATO_DEPTH_SEMITONES: f32 = 2.0;
/// Longest supported vibrato fade-in.
pub const MAX_VIBRATO_DELAY_SECONDS: f32 = 4.0;
/// Steepest supported amp-decay keyboard tracking (decay time `∝ (f / C4)^-k`).
pub const MAX_DECAY_KEYTRACK: f32 = 2.0;
/// Minimum supported envelope stage time (`0.1 ms`) for snappy percussive synthesis.
pub const MIN_ENVELOPE_STAGE_SECS: f32 = 0.0001;
/// Default pitch-envelope attack time (`0.1 ms`) so transient AD pitch drops/whips start immediately
/// at their target offset unless an explicit slower `pitch_attack` ramp is requested.
pub const DEFAULT_PITCH_ATTACK_SECS: f32 = MIN_ENVELOPE_STAGE_SECS;
/// Default MPE channel-pressure to filter-cutoff sensitivity in semitones (`+1 octave` at full pressure).
pub const DEFAULT_MPE_PRESSURE_TO_CUTOFF_ST: f32 = 12.0;
/// Symmetric clamp bound on MPE cutoff modulation depth in semitones (`±8 octaves`).
const MAX_MPE_CUTOFF_MOD_SEMITONES: f32 = 96.0;

/// Listed `gain` range; the upper limit is about +18 dB over unity (stdlib presets use up to 5.45).
pub(crate) const GAIN_RANGE: ListedRange = ListedRange::new(0.0, 8.0);
/// Listed `resonance` range.
pub(crate) const RESONANCE_RANGE: ListedRange = ListedRange::new(0.0, 1.0);
/// Listed `attack` range in seconds.
pub(crate) const ATTACK_RANGE_SECS: ListedRange = ListedRange::new(MIN_ENVELOPE_STAGE_SECS, 5.0);
/// Listed `decay` range in seconds (allows natural Piano 18 s and Upright 24 s tails).
pub(crate) const DECAY_RANGE_SECS: ListedRange = ListedRange::new(0.001, 30.0);
/// Listed `release` range in seconds.
pub(crate) const RELEASE_RANGE_SECS: ListedRange = ListedRange::new(0.001, 10.0);
/// Listed `lfo_rate` range in Hz.
pub(crate) const LFO_RATE_RANGE_HZ: ListedRange = ListedRange::new(0.0, 30.0);
/// Listed `lfo_depth` range.
pub(crate) const LFO_DEPTH_RANGE: ListedRange = ListedRange::new(0.0, 1.0);
/// Listed `pitch` range (frequency ratio, `1.0` = unchanged).
pub(crate) const PITCH_RANGE: ListedRange = ListedRange::new(0.0001, 16.0);
/// Listed `detune` range in semitones.
const DETUNE_RANGE_SEMITONES: ListedRange = ListedRange::new(-24.0, 24.0);
/// Listed `filter_attack` range in seconds.
const FILTER_ATTACK_RANGE_SECS: ListedRange = ListedRange::new(MIN_ENVELOPE_STAGE_SECS, 10.0);
/// Listed `filter_release` range in seconds.
const FILTER_RELEASE_RANGE_SECS: ListedRange = ListedRange::new(0.001, 10.0);
/// Listed `filter_env_amount` range. Magnitudes up to 96 are semitones; larger magnitudes are an
/// additive depth in Hz (see `OscillatorVoice::compute_mpe_cutoff_mod_for_level`), bounded to the
/// audible band.
pub(crate) const FILTER_ENV_AMOUNT_RANGE: ListedRange = ListedRange::new(-20_000.0, 20_000.0);
/// Documentation describing both regimes of `filter_env_amount`.
pub(crate) const FILTER_ENV_AMOUNT_DOC: &str = "Filter envelope depth: magnitudes up to 96 are semitones, larger magnitudes are an additive depth in Hz";

/// `PolySynthState` struct.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct PolySynthState {
    /// Map of MIDI Channel (0-15) to selected Patch.
    pub channel_map: [Option<PolySynthPatch>; 32],
    /// Global output gain.
    #[serde(default = "default_gain")]
    pub gain: f32,
    /// Timbre / filter overdrive depth (`0.0` to `1.0`).
    #[serde(default)]
    pub timbre: f32,
    /// Unison thickness (`0.0` to `1.0`).
    #[serde(default)]
    pub unison: f32,
    /// Secondary oscillator waveform.
    #[serde(default)]
    pub waveform_secondary: Option<PolySynthPatch>,
    /// Global oscillator mix (`0.0` = only A, `1.0` = only B).
    #[serde(default = "default_osc_mix")]
    pub osc_mix: f32,
    /// Detune between oscillators in semitones.
    #[serde(default)]
    pub osc_detune: f32,
    /// ADSR attack time in seconds.
    #[serde(default = "default_attack")]
    pub attack: f32,
    /// AHDSR hold time at peak level before decay (seconds, `0.0` = classic ADSR).
    #[serde(default)]
    pub hold: f32,
    /// ADSR decay time in seconds.
    #[serde(default = "default_decay")]
    pub decay: f32,
    /// ADSR sustain level (`0.0` to `1.0`).
    #[serde(default = "default_sustain")]
    pub sustain: f32,
    /// ADSR release time in seconds.
    pub release: f32,
    /// Amplitude attack curve (`[-1.0, 1.0]`).
    #[serde(default)]
    pub attack_curve: f32,
    /// Amplitude decay curve (`[-1.0, 1.0]`).
    #[serde(default = "default_neg_curve")]
    pub decay_curve: f32,
    /// Amplitude release curve (`[-1.0, 1.0]`).
    #[serde(default = "default_neg_curve")]
    pub release_curve: f32,
    /// Filter envelope attack time in seconds.
    #[serde(default = "default_attack")]
    pub filter_attack: f32,
    /// Filter envelope AHDSR hold time at peak level before decay (seconds).
    #[serde(default)]
    pub filter_hold: f32,
    /// Whether `filter_hold` was explicitly configured independently of amp `hold`.
    #[serde(default)]
    pub has_custom_filter_hold: bool,
    /// Filter envelope decay time in seconds.
    #[serde(default = "default_decay")]
    pub filter_decay: f32,
    /// Filter envelope sustain level (`0.0` to `1.0`).
    #[serde(default = "default_sustain_filter")]
    pub filter_sustain: f32,
    /// Filter envelope release time in seconds.
    #[serde(default = "default_release")]
    pub filter_release: f32,
    /// Whether an independent filter ADSR has been explicitly configured.
    #[serde(default)]
    pub has_custom_filter_adsr: bool,
    /// Filter envelope attack tension curve (`[-1.0, 1.0]`).
    #[serde(default)]
    pub filter_attack_curve: f32,
    /// Filter envelope decay tension curve (`[-1.0, 1.0]`).
    #[serde(default)]
    pub filter_decay_curve: f32,
    /// Filter envelope release tension curve (`[-1.0, 1.0]`).
    #[serde(default)]
    pub filter_release_curve: f32,
    /// Bipolar filter envelope modulation depth (semitones `[-96.0, 96.0]`, normalized, or Hz).
    #[serde(default)]
    pub filter_env_amount: f32,
    /// Filter keyboard tracking (`[0.0, 1.0]`, `1.0` = 1V/oct around C4).
    #[serde(default = "default_keytrack")]
    pub filter_keytrack: f32,
    /// Amp-decay keyboard tracking exponent `k` (`[0.0, MAX_DECAY_KEYTRACK]`).
    #[serde(default)]
    pub decay_keytrack: f32,
    /// Multi-mode per-voice filter topology.
    #[serde(default)]
    pub filter_type: PolySynthFilterType,
    /// Single-trigger legato mode (`true` = overlapping notes glide without retriggering envelopes).
    #[serde(default)]
    pub legato: bool,
    /// Shared velocity modulation matrix.
    #[serde(default = "VelocityMatrix::default_synth")]
    pub velocity_matrix: VelocityMatrix,
    /// Pitch envelope attack time in seconds.
    #[serde(default = "default_attack_pitch")]
    pub pitch_attack: f32,
    /// Pitch envelope decay time in seconds.
    #[serde(default = "default_decay_pitch")]
    pub pitch_decay: f32,
    /// Pitch envelope sustain level.
    #[serde(default = "default_sustain_pitch")]
    pub pitch_sustain: f32,
    /// Pitch envelope release time in seconds.
    #[serde(default = "default_release_pitch")]
    pub pitch_release: f32,
    /// Pitch envelope modulation amount in semitones.
    #[serde(default)]
    pub pitch_env_amount: f32,
    /// Custom tuning table.
    #[serde(skip)]
    #[cfg_attr(feature = "bevy", reflect(ignore))]
    pub tuning_table: Option<Arc<crate::tuning::Tuning>>,
    /// Color parameter (Bitcrush / Decimate amount).
    #[serde(default)]
    pub color: f32,
    /// Filter cutoff frequency (Hz).
    #[serde(default = "default_cutoff")]
    pub cutoff: f32,
    /// Filter resonance (`0.0` to `1.0`).
    #[serde(default = "default_resonance")]
    pub resonance: f32,
    /// MPE Pitch Bend range in semitones.
    #[serde(default = "default_mpe_bend")]
    pub mpe_bend_range: f32,
    /// Pressure modulation to gain (`0.0` to `1.0`).
    #[serde(default)]
    pub mod_pressure_to_gain: f32,
    /// Pressure modulation to cutoff in semitones (`-96.0..=96.0`).
    #[serde(default = "default_mpe_p_cutoff")]
    pub mod_pressure_to_cutoff: f32,
    #[serde(default)]
    pub mod_timbre_to_cutoff: f32,
    /// Selected Voice Mode (`0.0` = Poly, `1.0` = Mono, `2.0` = Legato).
    #[serde(default)]
    pub voice_mode: f32,
    /// Maximum active polyphonic voices (`1` enables monophonic voice mode).
    #[serde(default = "default_max_voices")]
    pub max_voices: usize,
    /// Glide (portamento) rate (`0.0` to `1.0`).
    #[serde(default)]
    pub glide: f32,
    /// LFO Rate in Hz (`0.0` to `30.0`).
    #[serde(default)]
    pub lfo_rate: f32,
    /// LFO Cutoff Modulation Depth (`0.0` to `1.0`).
    #[serde(default)]
    pub lfo_depth: f32,
    /// Amplitude tremolo LFO rate in Hz (default `4.0`).
    #[serde(default = "default_tremolo_rate")]
    pub tremolo_rate: f32,
    /// Amplitude tremolo LFO depth in `[0.0, 1.0]` (`0.0` = off).
    #[serde(default)]
    pub tremolo_depth: f32,
    /// Per-voice pitch vibrato rate in Hz (`0.0` = off).
    #[serde(default)]
    pub vibrato_rate: f32,
    /// Per-voice pitch vibrato depth in semitones (`0.0` = off).
    #[serde(default)]
    pub vibrato_depth: f32,
    /// Time in seconds over which vibrato fades in after each note onset.
    #[serde(default)]
    pub vibrato_delay: f32,
    /// Master pitch ratio (`1.0` = normal pitch).
    #[serde(default = "default_pitch")]
    pub pitch: f32,
    /// Track stereo position (`-1.0` = left, `0.0` = centre, `1.0` = right).
    #[serde(default)]
    pub pan: f32,
    /// Depth of the pitch-tracked keyboard stereo image (`0.0`..=`1.0`).
    #[serde(default = "default_keyboard_pan")]
    pub keyboard_pan: f32,
    /// Stereo spread width (`0.0` = collapsed mono `L == R`, `1.0` = full stereo unison & chord width).
    #[serde(default = "default_stereo_spread")]
    pub stereo_spread: f32,
    /// Whether `unison` was explicitly set by parameter rather than inferred from `spread`.
    #[serde(default)]
    pub unison_explicit: bool,
    /// Physical-model pitch tension/scoop drift depth (`0.0` = off, `1.0` = default).
    #[serde(default = "default_pitch_drift")]
    pub pitch_drift: f32,
    /// Per-voice deterministic analog component slop (`0.0..=1.0`, default `0.0`).
    #[serde(default)]
    pub slop: f32,
    /// `PolyBLEP` hard oscillator sync depth (`0.0..=1.0`, default `0.0`).
    #[serde(default)]
    pub osc_sync: f32,
    /// Linear cross-modulation FM depth (`0.0..=1.0`, default `0.0`).
    #[serde(default)]
    pub fm_amount: f32,
    /// Unison voice-stack spread mode (`0` = vintage 5-voice ensemble, `1` = festival 7-voice supersaw).
    #[serde(default)]
    pub unison_mode: UnisonMode,
}

const DEFAULT_SPREAD_AUTO_UNISON: f32 = 0.65;
const DEFAULT_SUPERSAW_AUTO_UNISON: f32 = 0.88;
const fn default_max_voices() -> usize {
    16
}
const fn default_tremolo_rate() -> f32 {
    4.0
}
const fn default_gain() -> f32 {
    0.5
}
const fn default_keyboard_pan() -> f32 {
    1.0
}
const fn default_stereo_spread() -> f32 {
    1.0
}
const fn default_pitch_drift() -> f32 {
    1.0
}
const fn default_pitch() -> f32 {
    1.0
}
const fn default_attack() -> f32 {
    0.01
}
const fn default_decay() -> f32 {
    0.1
}
const fn default_sustain() -> f32 {
    0.5
}
const fn default_release() -> f32 {
    0.2
}
const fn default_neg_curve() -> f32 {
    -0.5
}
const fn default_keytrack() -> f32 {
    0.5
}
const fn default_cutoff() -> f32 {
    20000.0
}
const fn default_resonance() -> f32 {
    0.0
}
const fn default_osc_mix() -> f32 {
    0.0
}
const fn default_mpe_bend() -> f32 {
    48.0
}
const fn default_mpe_p_cutoff() -> f32 {
    DEFAULT_MPE_PRESSURE_TO_CUTOFF_ST
}
const fn default_sustain_filter() -> f32 {
    0.8
}
const fn default_attack_pitch() -> f32 {
    DEFAULT_PITCH_ATTACK_SECS
}
const fn default_decay_pitch() -> f32 {
    0.1
}
const fn default_sustain_pitch() -> f32 {
    0.0
}
const fn default_release_pitch() -> f32 {
    0.1
}

impl Default for PolySynthState {
    fn default() -> Self {
        let mut map = [None; 32];
        for m in map.iter_mut().take(16) {
            *m = Some(PolySynthPatch::Pulse);
        }
        map[2] = Some(PolySynthPatch::Pad);
        map[3] = Some(PolySynthPatch::Pluck);
        map[4] = Some(PolySynthPatch::Fire);
        map[11] = Some(PolySynthPatch::Jump);
        map[12] = Some(PolySynthPatch::PlaceSand);
        map[13] = Some(PolySynthPatch::PlaceWater);
        map[14] = Some(PolySynthPatch::PlaceFire);
        map[15] = Some(PolySynthPatch::PlaceWall);
        map[16] = Some(PolySynthPatch::Goal);
        Self {
            channel_map: map,
            gain: default_gain(),
            timbre: 0.0,
            unison: 0.0,
            waveform_secondary: None,
            osc_mix: default_osc_mix(),
            osc_detune: 0.0,
            attack: default_attack(),
            hold: 0.0,
            decay: default_decay(),
            sustain: default_sustain(),
            release: default_release(),
            attack_curve: 0.0,
            decay_curve: default_neg_curve(),
            release_curve: default_neg_curve(),
            filter_attack: default_attack(),
            filter_hold: 0.0,
            has_custom_filter_hold: false,
            filter_decay: default_decay(),
            filter_sustain: default_sustain_filter(),
            filter_release: default_release(),
            has_custom_filter_adsr: false,
            filter_attack_curve: 0.0,
            filter_decay_curve: 0.0,
            filter_release_curve: 0.0,
            filter_env_amount: 0.0,
            filter_keytrack: default_keytrack(),
            decay_keytrack: 0.0,
            filter_type: PolySynthFilterType::SvfLp,
            legato: false,
            velocity_matrix: VelocityMatrix::default_synth(),
            pitch_attack: default_attack_pitch(),
            pitch_decay: default_decay_pitch(),
            pitch_sustain: default_sustain_pitch(),
            pitch_release: default_release_pitch(),
            pitch_env_amount: 0.0,
            tuning_table: None,
            color: 0.0,
            cutoff: default_cutoff(),
            resonance: default_resonance(),
            mpe_bend_range: default_mpe_bend(),
            mod_pressure_to_gain: 0.0,
            mod_pressure_to_cutoff: default_mpe_p_cutoff(),
            mod_timbre_to_cutoff: 0.0,
            voice_mode: 0.0,
            max_voices: default_max_voices(),
            glide: 0.0,
            lfo_rate: 0.0,
            lfo_depth: 0.0,
            tremolo_rate: default_tremolo_rate(),
            tremolo_depth: 0.0,
            vibrato_rate: 0.0,
            vibrato_depth: 0.0,
            vibrato_delay: 0.0,
            pitch: default_pitch(),
            pan: 0.0,
            keyboard_pan: default_keyboard_pan(),
            stereo_spread: default_stereo_spread(),
            unison_explicit: false,
            pitch_drift: default_pitch_drift(),
            slop: 0.0,
            osc_sync: 0.0,
            fm_amount: 0.0,
            unison_mode: UnisonMode::VintageEnsemble,
        }
    }
}

impl PolySynthState {
    pub(crate) const fn promote_supersaw_default_unison(&mut self, patch: PolySynthPatch) {
        if matches!(patch, PolySynthPatch::Supersaw)
            && !self.unison_explicit
            && self.unison < DEFAULT_SUPERSAW_AUTO_UNISON
        {
            self.unison = DEFAULT_SUPERSAW_AUTO_UNISON;
        }
    }

    /// Limits every field with a listed range to that range, so the parameter metadata describes
    /// what the voices receive whichever setter stored the value.
    pub(crate) const fn apply_listed_ranges(&mut self) {
        self.gain = GAIN_RANGE.apply(self.gain);
        self.resonance = RESONANCE_RANGE.apply(self.resonance);
        self.attack = ATTACK_RANGE_SECS.apply(self.attack);
        self.decay = DECAY_RANGE_SECS.apply(self.decay);
        self.release = RELEASE_RANGE_SECS.apply(self.release);
        self.lfo_rate = LFO_RATE_RANGE_HZ.apply(self.lfo_rate);
        self.lfo_depth = LFO_DEPTH_RANGE.apply(self.lfo_depth);
        self.pitch = PITCH_RANGE.apply(self.pitch);
        self.osc_detune = DETUNE_RANGE_SEMITONES.apply(self.osc_detune);
        self.filter_attack = FILTER_ATTACK_RANGE_SECS.apply(self.filter_attack);
        self.filter_release = FILTER_RELEASE_RANGE_SECS.apply(self.filter_release);
        self.filter_env_amount = FILTER_ENV_AMOUNT_RANGE.apply(self.filter_env_amount);
    }

    fn apply_spread_param(&mut self, value: f32) {
        let sp = value.clamp(0.0, 1.0);
        self.stereo_spread = sp;
        if !self.unison_explicit && sp > 0.0 {
            self.unison = self.unison.max(sp * DEFAULT_SPREAD_AUTO_UNISON);
        }
    }

    fn apply_secondary_named_param(&mut self, name: &str, v: f32) {
        match name {
            "color" => self.color = v,
            "cutoff" => self.cutoff = v,
            "resonance" | "res" => self.resonance = v,
            "mix" | "osc_mix" => self.osc_mix = v.clamp(0.0, 1.0),
            "detune" | "detune_amt" | "osc_detune" => self.osc_detune = v,
            "mpe_bend" => self.mpe_bend_range = v.clamp(0.0, 96.0),
            "mpe_p_gain" | "aftertouch" => self.mod_pressure_to_gain = v.clamp(0.0, 1.0),
            "mpe_p_cutoff" | "mpe_p_cut" | "mod_pressure_to_cutoff" => {
                self.mod_pressure_to_cutoff =
                    v.clamp(-MAX_MPE_CUTOFF_MOD_SEMITONES, MAX_MPE_CUTOFF_MOD_SEMITONES);
            }
            "mpe_t_cutoff" | "mpe_t_cut" | "mod_timbre_to_cutoff" => {
                self.mod_timbre_to_cutoff =
                    v.clamp(-MAX_MPE_CUTOFF_MOD_SEMITONES, MAX_MPE_CUTOFF_MOD_SEMITONES);
            }
            "patch_b" | "waveform_secondary" => {
                if let Some(p) = PolySynthPatch::from_f32(v) {
                    self.waveform_secondary = Some(p);
                }
            }
            "voice_mode" => self.voice_mode = v,
            "voices" | "polyphony" | "max_voices" => {
                let count = ((v + 0.5) as usize).clamp(1, 32);
                self.max_voices = count;
                if count == 1 && self.voice_mode < 1.0 {
                    self.voice_mode = 1.0;
                }
            }
            "glide" | "portamento" => self.glide = v,
            "lfo_rate" => self.lfo_rate = v,
            "lfo_depth" => self.lfo_depth = v,
            "tremolo_rate" => self.tremolo_rate = v.clamp(0.0, 30.0),
            "tremolo_depth" => self.tremolo_depth = v.clamp(0.0, 1.0),
            "pitch" | "poly_pitch" => self.pitch = v,
            "pan" => self.pan = v.clamp(-1.0, 1.0),
            "keyboard_pan" => self.keyboard_pan = v.clamp(0.0, 1.0),
            PARAM_VIBRATO_RATE => self.vibrato_rate = v.clamp(0.0, MAX_VIBRATO_RATE_HZ),
            PARAM_VIBRATO_DEPTH => {
                self.vibrato_depth = v.clamp(0.0, MAX_VIBRATO_DEPTH_SEMITONES);
            }
            PARAM_VIBRATO_DELAY => {
                self.vibrato_delay = v.clamp(0.0, MAX_VIBRATO_DELAY_SECONDS);
            }
            PARAM_DECAY_KEYTRACK => {
                self.decay_keytrack = v.clamp(0.0, MAX_DECAY_KEYTRACK);
            }
            "pitch_drift" => self.pitch_drift = v.clamp(0.0, 1.0),
            PARAM_SLOP | "analog_slop" => self.slop = v.clamp(0.0, 1.0),
            PARAM_OSC_SYNC | "sync" | "hard_sync" => self.osc_sync = v.clamp(0.0, 1.0),
            PARAM_FM_AMOUNT | "fm" => self.fm_amount = v.clamp(0.0, 1.0),
            PARAM_UNISON_MODE => self.unison_mode = UnisonMode::from_f32(v),
            "spread" | "stereo_spread" => self.apply_spread_param(v),
            "drive" | "saturation" => {
                let d = v.clamp(0.0, 4.0);
                self.timbre = (d * 0.35).clamp(0.0, 1.0);
            }
            "bark" => {
                self.color = v.clamp(0.0, 1.0);
                if self.timbre <= 0.0 {
                    self.timbre = (v.clamp(0.0, 4.0) * 0.35).clamp(0.0, 1.0);
                }
            }
            "wave" => {
                let patch = match v as u32 {
                    0 => Some(PolySynthPatch::Sine),
                    1 => Some(PolySynthPatch::Triangle),
                    2 => Some(PolySynthPatch::Pulse),
                    3 => Some(PolySynthPatch::Saw),
                    4 => Some(PolySynthPatch::Pad),
                    5 => Some(PolySynthPatch::Pluck),
                    _ => None,
                };
                if let Some(p) = patch {
                    self.channel_map[0] = Some(p);
                }
            }
            "osc1_waveform" | "osc2_waveform" | "osc3_waveform" => {}
            _ => {
                crate::logging::warn!("Unknown parameter in PolySynthState::set_parameter: {name}");
            }
        }
    }
}

crate::impl_node_state!(PolySynthState, "Poly Synth", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            "gain" => Some(0),
            "cutoff" => Some(1),
            "resonance" | "res" => Some(2),
            "attack" | "poly_attack" => Some(3),
            "decay" | "poly_decay" => Some(4),
            "sustain" | "poly_sustain" => Some(5),
            "release" | "poly_release" => Some(6),
            "waveform" | "poly_waveform" | "patch" => Some(7),
            "timbre" | "mod_wheel" | "tine_mix" | "tine" => Some(8),
            "lfo_rate" => Some(9),
            "lfo_depth" => Some(10),
            PARAM_VIBRATO_RATE => Some(11),
            PARAM_VIBRATO_DEPTH => Some(12),
            PARAM_VIBRATO_DELAY => Some(13),
            PARAM_DECAY_KEYTRACK => Some(14),
            "mpe_p_gain" | "aftertouch" => Some(15),
            "mpe_bend" => Some(16),
            "pitch" | "poly_pitch" => Some(17),
            "pan" => Some(18),
            "pitch_drift" => Some(19),
            "unison" => Some(20),
            "glide" | "portamento" => Some(21),
            "filter_env_amount" | "env_mod" => Some(22),
            "detune" | "detune_amt" | "osc_detune" => Some(23),
            "filter_type" => Some(24),
            "legato" => Some(25),
            "vel_to_amp" => Some(26),
            "vel_to_cutoff" | "vel_to_cutoff_st" => Some(27),
            "vel_to_filter_env" => Some(28),
            "vel_to_attack" => Some(29),
            "vel_curve" => Some(30),
            "mix" | "osc_mix" => Some(31),
            "patch_b" | "waveform_secondary" => Some(32),
            "filter_attack_curve" => Some(33),
            "filter_decay_curve" => Some(34),
            "filter_release_curve" => Some(35),
            "vel_to_sample_offset" => Some(36),
            "release_vel_to_release" => Some(37),
            "voice_mode" => Some(38),
            "keyboard_pan" => Some(39),
            "filter_attack" => Some(40),
            "filter_decay" => Some(41),
            "filter_sustain" => Some(42),
            "filter_release" => Some(43),
            "voices" | "polyphony" | "max_voices" => Some(44),
            "filter_keytrack" => Some(45),
            "tremolo_rate" => Some(46),
            "tremolo_depth" => Some(47),
            "attack_curve" => Some(48),
            "decay_curve" => Some(49),
            "release_curve" => Some(50),
            "mpe_p_cutoff" | "mpe_p_cut" | "mod_pressure_to_cutoff" => Some(51),
            "spread" | "stereo_spread" => Some(52),
            PARAM_SLOP | "analog_slop" => Some(53),
            PARAM_OSC_SYNC | "sync" | "hard_sync" => Some(54),
            PARAM_FM_AMOUNT | "fm" => Some(55),
            PARAM_UNISON_MODE => Some(56),
            PARAM_HOLD | "poly_hold" => Some(57),
            PARAM_FILTER_HOLD => Some(58),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        if !value.is_finite() {
            return;
        }
        match idx {
            0 => self.gain = value,
            1 => self.cutoff = value,
            2 => self.resonance = value,
            3 => self.attack = value.max(MIN_ENVELOPE_STAGE_SECS),
            4 => self.decay = value.max(MIN_ENVELOPE_STAGE_SECS),
            5 => self.sustain = value.clamp(0.0, 1.0),
            6 => self.release = value.max(MIN_ENVELOPE_STAGE_SECS),
            7 => {
                if let Some(p) = PolySynthPatch::from_f32(value) {
                    self.channel_map[0] = Some(p);
                    self.promote_supersaw_default_unison(p);
                }
            }
            8 => self.timbre = value,
            9 => self.lfo_rate = value,
            10 => self.lfo_depth = value,
            11 => self.vibrato_rate = value.clamp(0.0, MAX_VIBRATO_RATE_HZ),
            12 => self.vibrato_depth = value.clamp(0.0, MAX_VIBRATO_DEPTH_SEMITONES),
            13 => self.vibrato_delay = value.clamp(0.0, MAX_VIBRATO_DELAY_SECONDS),
            14 => self.decay_keytrack = value.clamp(0.0, MAX_DECAY_KEYTRACK),
            15 => self.mod_pressure_to_gain = value.clamp(0.0, 1.0),
            16 => self.mpe_bend_range = value.clamp(0.0, 96.0),
            17 => self.pitch = value,
            18 => self.pan = value.clamp(-1.0, 1.0),
            19 => self.pitch_drift = value.clamp(0.0, 1.0),
            20 => {
                self.unison = value.clamp(0.0, 1.0);
                self.unison_explicit = true;
            }
            21 => self.glide = value.clamp(0.0, 1.0),
            22 => self.filter_env_amount = value,
            23 => self.osc_detune = value,
            24 => self.filter_type = PolySynthFilterType::from_f32(value),
            25 => self.legato = value >= 0.5,
            26 => self.velocity_matrix.vel_to_amp = value.clamp(0.0, 1.0),
            27 => self.velocity_matrix.vel_to_cutoff_st = value.clamp(-60.0, 60.0),
            28 => self.velocity_matrix.vel_to_filter_env = value.clamp(-1.0, 1.0),
            29 => self.velocity_matrix.vel_to_attack = value.clamp(-1.0, 1.0),
            30 => self.velocity_matrix.vel_curve = value.clamp(-1.0, 1.0),
            31 => self.osc_mix = value.clamp(0.0, 1.0),
            32 => {
                if let Some(p) = PolySynthPatch::from_f32(value) {
                    self.waveform_secondary = Some(p);
                }
            }
            33 => self.filter_attack_curve = value.clamp(-1.0, 1.0),
            34 => self.filter_decay_curve = value.clamp(-1.0, 1.0),
            35 => self.filter_release_curve = value.clamp(-1.0, 1.0),
            36 => self.velocity_matrix.vel_to_sample_offset = value.clamp(-1.0, 1.0),
            37 => self.velocity_matrix.release_vel_to_release = value.clamp(-1.0, 1.0),
            38 => self.voice_mode = value,
            39 => self.keyboard_pan = value.clamp(0.0, 1.0),
            40 => {
                self.filter_attack = value.max(MIN_ENVELOPE_STAGE_SECS);
                self.has_custom_filter_adsr = true;
            }
            41 => {
                self.filter_decay = value.max(MIN_ENVELOPE_STAGE_SECS);
                self.has_custom_filter_adsr = true;
            }
            42 => {
                self.filter_sustain = value.clamp(0.0, 1.0);
                self.has_custom_filter_adsr = true;
            }
            43 => {
                self.filter_release = value.max(MIN_ENVELOPE_STAGE_SECS);
                self.has_custom_filter_adsr = true;
            }
            44 => {
                let count = ((value + 0.5) as usize).clamp(1, 32);
                self.max_voices = count;
                if count == 1 && self.voice_mode < 1.0 {
                    self.voice_mode = 1.0;
                }
            }
            45 => self.filter_keytrack = value.clamp(0.0, 1.0),
            46 => self.tremolo_rate = value.clamp(0.0, 30.0),
            47 => self.tremolo_depth = value.clamp(0.0, 1.0),
            48 => self.attack_curve = value.clamp(-1.0, 1.0),
            49 => self.decay_curve = value.clamp(-1.0, 1.0),
            50 => self.release_curve = value.clamp(-1.0, 1.0),
            51 => {
                self.mod_pressure_to_cutoff =
                    value.clamp(-MAX_MPE_CUTOFF_MOD_SEMITONES, MAX_MPE_CUTOFF_MOD_SEMITONES);
            }
            52 => self.apply_spread_param(value),
            53 => self.slop = value.clamp(0.0, 1.0),
            54 => self.osc_sync = value.clamp(0.0, 1.0),
            55 => self.fm_amount = value.clamp(0.0, 1.0),
            56 => self.unison_mode = UnisonMode::from_f32(value),
            57 => self.hold = value.clamp(0.0, MAX_HOLD_SECS),
            58 => {
                self.filter_hold = value.clamp(0.0, MAX_HOLD_SECS);
                self.has_custom_filter_hold = true;
            }
            _ => {}
        }
        self.apply_listed_ranges();
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control().filter(|v| v.is_finite()) {
            match name {
                "gain" => self.gain = v,
                "timbre" | "mod_wheel" | "tine_mix" | "tine" => self.timbre = v,
                "unison" => {
                    self.unison = v.clamp(0.0, 1.0);
                    self.unison_explicit = true;
                }
                "attack" | "poly_attack" => {
                    self.attack = v.max(MIN_ENVELOPE_STAGE_SECS);
                }
                PARAM_HOLD | "poly_hold" => {
                    self.hold = v.clamp(0.0, MAX_HOLD_SECS);
                }
                "decay" | "poly_decay" => self.decay = v.max(MIN_ENVELOPE_STAGE_SECS),
                "sustain" | "poly_sustain" => self.sustain = v.clamp(0.0, 1.0),
                "release" | "poly_release" => self.release = v.max(MIN_ENVELOPE_STAGE_SECS),
                "attack_curve" => self.attack_curve = v.clamp(-1.0, 1.0),
                "decay_curve" => self.decay_curve = v.clamp(-1.0, 1.0),
                "release_curve" => self.release_curve = v.clamp(-1.0, 1.0),
                "filter_attack" => {
                    self.filter_attack = v.max(MIN_ENVELOPE_STAGE_SECS);
                    self.has_custom_filter_adsr = true;
                }
                PARAM_FILTER_HOLD => {
                    self.filter_hold = v.clamp(0.0, MAX_HOLD_SECS);
                    self.has_custom_filter_hold = true;
                }
                "filter_decay" => {
                    self.filter_decay = v.max(MIN_ENVELOPE_STAGE_SECS);
                    self.has_custom_filter_adsr = true;
                }
                "filter_sustain" => {
                    self.filter_sustain = v.clamp(0.0, 1.0);
                    self.has_custom_filter_adsr = true;
                }
                "filter_release" => {
                    self.filter_release = v.max(MIN_ENVELOPE_STAGE_SECS);
                    self.has_custom_filter_adsr = true;
                }
                "filter_attack_curve" => self.filter_attack_curve = v.clamp(-1.0, 1.0),
                "filter_decay_curve" => self.filter_decay_curve = v.clamp(-1.0, 1.0),
                "filter_release_curve" => self.filter_release_curve = v.clamp(-1.0, 1.0),
                "filter_env_amount" | "env_mod" => self.filter_env_amount = v,
                "filter_keytrack" => self.filter_keytrack = v.clamp(0.0, 1.0),
                "filter_type" => self.filter_type = PolySynthFilterType::from_f32(v),
                "legato" => self.legato = v >= 0.5,
                "vel_curve" => self.velocity_matrix.vel_curve = v.clamp(-1.0, 1.0),
                "vel_to_amp" => self.velocity_matrix.vel_to_amp = v.clamp(0.0, 1.0),
                "vel_to_cutoff" | "vel_to_cutoff_st" => {
                    self.velocity_matrix.vel_to_cutoff_st = v.clamp(-60.0, 60.0);
                }
                "vel_to_filter_env" => self.velocity_matrix.vel_to_filter_env = v.clamp(-1.0, 1.0),
                "vel_to_attack" => self.velocity_matrix.vel_to_attack = v.clamp(-1.0, 1.0),
                "vel_to_sample_offset" => {
                    self.velocity_matrix.vel_to_sample_offset = v.clamp(-1.0, 1.0);
                }
                "release_vel_to_release" => {
                    self.velocity_matrix.release_vel_to_release = v.clamp(-1.0, 1.0);
                }
                "pitch_attack" => self.pitch_attack = v.max(MIN_ENVELOPE_STAGE_SECS),
                "pitch_decay" => self.pitch_decay = v.max(MIN_ENVELOPE_STAGE_SECS),
                "pitch_sustain" => self.pitch_sustain = v.clamp(0.0, 1.0),
                "pitch_release" => self.pitch_release = v.max(MIN_ENVELOPE_STAGE_SECS),
                "pitch_env_amount" => self.pitch_env_amount = v,
                "waveform" | "poly_waveform" | "patch" => {
                    if let Some(p) = PolySynthPatch::from_f32(v) {
                        self.channel_map[0] = Some(p);
                        self.promote_supersaw_default_unison(p);
                    }
                }
                other => self.apply_secondary_named_param(other, v),
            }
            self.apply_listed_ranges();
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        match name {
            "gain" => Some(DataValue::Control(self.gain)),
            "timbre" | "mod_wheel" | "tine_mix" | "tine" => Some(DataValue::Control(self.timbre)),
            "lfo_rate" => Some(DataValue::Control(self.lfo_rate)),
            "lfo_depth" => Some(DataValue::Control(self.lfo_depth)),
            "tremolo_rate" => Some(DataValue::Control(self.tremolo_rate)),
            "tremolo_depth" => Some(DataValue::Control(self.tremolo_depth)),
            "unison" => Some(DataValue::Control(self.unison)),
            "attack" | "poly_attack" => Some(DataValue::Control(self.attack)),
            PARAM_HOLD | "poly_hold" => Some(DataValue::Control(self.hold)),
            "decay" | "poly_decay" => Some(DataValue::Control(self.decay)),
            "sustain" | "poly_sustain" => Some(DataValue::Control(self.sustain)),
            "release" | "poly_release" => Some(DataValue::Control(self.release)),
            "attack_curve" => Some(DataValue::Control(self.attack_curve)),
            "decay_curve" => Some(DataValue::Control(self.decay_curve)),
            "release_curve" => Some(DataValue::Control(self.release_curve)),
            "filter_attack" => Some(DataValue::Control(self.filter_attack)),
            PARAM_FILTER_HOLD => Some(DataValue::Control(self.filter_hold)),
            "filter_decay" => Some(DataValue::Control(self.filter_decay)),
            "filter_sustain" => Some(DataValue::Control(self.filter_sustain)),
            "filter_release" => Some(DataValue::Control(self.filter_release)),
            "filter_attack_curve" => Some(DataValue::Control(self.filter_attack_curve)),
            "filter_decay_curve" => Some(DataValue::Control(self.filter_decay_curve)),
            "filter_release_curve" => Some(DataValue::Control(self.filter_release_curve)),
            "filter_env_amount" | "env_mod" => Some(DataValue::Control(self.filter_env_amount)),
            "filter_keytrack" => Some(DataValue::Control(self.filter_keytrack)),
            "filter_type" => Some(DataValue::Control(self.filter_type.to_f32())),
            "legato" => Some(DataValue::Control(if self.legato { 1.0 } else { 0.0 })),
            "vel_curve" => Some(DataValue::Control(self.velocity_matrix.vel_curve)),
            "vel_to_amp" => Some(DataValue::Control(self.velocity_matrix.vel_to_amp)),
            "vel_to_cutoff" | "vel_to_cutoff_st" => {
                Some(DataValue::Control(self.velocity_matrix.vel_to_cutoff_st))
            }
            "vel_to_filter_env" => Some(DataValue::Control(self.velocity_matrix.vel_to_filter_env)),
            "vel_to_attack" => Some(DataValue::Control(self.velocity_matrix.vel_to_attack)),
            "vel_to_sample_offset" => Some(DataValue::Control(
                self.velocity_matrix.vel_to_sample_offset,
            )),
            "release_vel_to_release" => Some(DataValue::Control(
                self.velocity_matrix.release_vel_to_release,
            )),
            "pitch" | "poly_pitch" => Some(DataValue::Control(self.pitch)),
            "pitch_attack" => Some(DataValue::Control(self.pitch_attack)),
            "pitch_decay" => Some(DataValue::Control(self.pitch_decay)),
            "pitch_sustain" => Some(DataValue::Control(self.pitch_sustain)),
            "pitch_release" => Some(DataValue::Control(self.pitch_release)),
            "pitch_env_amount" => Some(DataValue::Control(self.pitch_env_amount)),
            "color" | "bark" => Some(DataValue::Control(self.color)),
            "cutoff" => Some(DataValue::Control(self.cutoff)),
            "resonance" | "res" => Some(DataValue::Control(self.resonance)),
            "mix" | "osc_mix" => Some(DataValue::Control(self.osc_mix)),
            "detune" | "detune_amt" | "osc_detune" => Some(DataValue::Control(self.osc_detune)),
            "mpe_bend" => Some(DataValue::Control(self.mpe_bend_range)),
            "mpe_p_gain" | "aftertouch" => Some(DataValue::Control(self.mod_pressure_to_gain)),
            "mpe_p_cutoff" => Some(DataValue::Control(self.mod_pressure_to_cutoff)),
            "mpe_t_cutoff" => Some(DataValue::Control(self.mod_timbre_to_cutoff)),
            "voice_mode" => Some(DataValue::Control(self.voice_mode)),
            "voices" | "polyphony" | "max_voices" => {
                Some(DataValue::Control(self.max_voices as f32))
            }
            "glide" | "portamento" => Some(DataValue::Control(self.glide)),
            "waveform" | "poly_waveform" | "patch" => Some(DataValue::Control(
                self.channel_map[0].unwrap_or(PolySynthPatch::Saw).to_f32(),
            )),
            "patch_b" | "waveform_secondary" => Some(DataValue::Control(
                self.waveform_secondary
                    .unwrap_or(PolySynthPatch::Saw)
                    .to_f32(),
            )),
            "pan" => Some(DataValue::Control(self.pan)),
            "keyboard_pan" => Some(DataValue::Control(self.keyboard_pan)),
            "spread" | "stereo_spread" => Some(DataValue::Control(self.stereo_spread)),
            PARAM_VIBRATO_RATE => Some(DataValue::Control(self.vibrato_rate)),
            PARAM_VIBRATO_DEPTH => Some(DataValue::Control(self.vibrato_depth)),
            PARAM_VIBRATO_DELAY => Some(DataValue::Control(self.vibrato_delay)),
            PARAM_DECAY_KEYTRACK => Some(DataValue::Control(self.decay_keytrack)),
            "pitch_drift" => Some(DataValue::Control(self.pitch_drift)),
            PARAM_SLOP | "analog_slop" => Some(DataValue::Control(self.slop)),
            PARAM_OSC_SYNC | "sync" | "hard_sync" => Some(DataValue::Control(self.osc_sync)),
            PARAM_FM_AMOUNT | "fm" => Some(DataValue::Control(self.fm_amount)),
            PARAM_UNISON_MODE => Some(DataValue::Control(self.unison_mode.to_f32())),
            _ => None,
        }
    }
});

#[cfg(test)]
mod tests;
