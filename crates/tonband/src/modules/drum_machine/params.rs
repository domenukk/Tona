use alloc::{vec, vec::Vec};

use serde::{Deserialize, Serialize};

use super::{
    DEFAULT_KIT_SPREAD, DrumMachineNode, DrumPadArticulation, MAX_DRUM_SEED, MAX_KIT_SPREAD,
    NOMINAL_VEL_NORM, PAD_IDX_CLOSED_HAT, PAD_IDX_OPEN_HAT, PAD_IDX_SNARE, PAD_IDX_TAMBOURINE,
    RoundRobinMode,
};
use crate::{
    constants::DRUM_PAD_COUNT,
    dsp::{DEFAULT_PADS, DrumHitDriftFactors, DrumModel},
    graph::DataValue,
};

const DEFAULT_PAD_GAIN: f32 = 1.0;
const DEFAULT_PAD_PAN: f32 = 0.0;
const MAX_DRUM_GAIN: f32 = 4.0;
const DEFAULT_SLICE_LEN: f32 = 1.0;
const DEFAULT_PAD_SCALAR: f32 = 0.5;
const MAX_DRUM_MODEL_INDEX: f32 = (DrumModel::COUNT - 1) as f32;
const MAX_CHOKE_GROUP: f32 = 16.0;
const DEFAULT_HAT_CHOKE_GROUP: f32 = 1.0;
const DEFAULT_SNARE_SNAP: f32 = 0.22;
const DEFAULT_TAMBOURINE_TONE: f32 = 0.92;
const MAX_CUTOFF_SEMITONES: f32 = 60.0;
const MAX_SAMPLE_OFFSET: f32 = 0.5;
const MIN_PITCH_CLAMP: f32 = 0.05;
pub(super) const MAX_PITCH_CLAMP: f32 = 1.5;
const TAMBOURINE_TONE_PRESERVE_MIN: f32 = 0.25;
const KIT_PITCH_MIDI_UPPER: f32 = 95.0;
const KIT_PITCH_MIDI_OFFSET: f32 = 36.0;
const KIT_PITCH_MIDI_SCALE: f32 = 38.0;
const KIT_PITCH_NORM_MAX: f32 = 1.2;
const KIT_PITCH_HZ_OFFSET: f32 = 68.0;
const KIT_PITCH_HZ_SCALE: f32 = 175.0;
const KIT_PITCH_HZ_MIN: f32 = 0.10;
const KIT_PITCH_HZ_BASE: f32 = 0.55;
const FAST_IDX_GAIN: u32 = 0;
const FAST_IDX_PAN: u32 = 1;
const FAST_IDX_SPREAD: u32 = 2;
const FAST_IDX_MASTER_TUNE: u32 = 3;
const FAST_IDX_ANALOG_DRIFT: u32 = 4;
const FAST_IDX_SEED: u32 = 5;
const PAD_CV_PREFIXES: [&str; 5] = ["gain", "pan", "pitch", "decay", "tone"];

#[must_use]
const fn default_pad_choke(pad_idx: usize) -> f32 {
    if pad_idx == PAD_IDX_CLOSED_HAT || pad_idx == PAD_IDX_OPEN_HAT {
        DEFAULT_HAT_CHOKE_GROUP
    } else {
        0.0
    }
}

const fn default_slice_len() -> f32 {
    DEFAULT_SLICE_LEN
}

const fn default_pad_gain() -> f32 {
    DEFAULT_PAD_GAIN
}

const fn default_drum_gain() -> f32 {
    DEFAULT_PAD_GAIN
}

const fn default_master_tune() -> f32 {
    DEFAULT_PAD_SCALAR
}

const fn default_kit_spread() -> f32 {
    DEFAULT_KIT_SPREAD
}

#[must_use]
const fn sanitize_clamped(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

#[must_use]
fn compute_kit_pitch_delta(v: f32) -> f32 {
    if v <= MAX_PITCH_CLAMP {
        v - DEFAULT_PAD_SCALAR
    } else if v < KIT_PITCH_MIDI_UPPER {
        ((v - KIT_PITCH_MIDI_OFFSET) / KIT_PITCH_MIDI_SCALE)
            .clamp(MIN_PITCH_CLAMP, KIT_PITCH_NORM_MAX)
            - DEFAULT_PAD_SCALAR
    } else {
        ((v - KIT_PITCH_HZ_OFFSET) / KIT_PITCH_HZ_SCALE).clamp(KIT_PITCH_HZ_MIN, KIT_PITCH_NORM_MAX)
            - KIT_PITCH_HZ_BASE
    }
}

#[must_use]
fn parse_pad_param_key(name: &str) -> Option<(usize, &str)> {
    if let Some(cv_rest) = name.strip_prefix("pad_") {
        for prefix in PAD_CV_PREFIXES {
            if let Some(idx_str) = cv_rest.strip_prefix(prefix)
                && !idx_str.is_empty()
                && let Ok(pad_idx) = idx_str.parse::<usize>()
                && pad_idx < DRUM_PAD_COUNT
            {
                return Some((pad_idx, prefix));
            }
        }
        return None;
    }
    let rest = name.strip_prefix("pad")?;
    let underscore_idx = rest.find('_')?;
    let Ok(pad_idx) = rest[..underscore_idx].parse::<usize>() else {
        return None;
    };
    (pad_idx < DRUM_PAD_COUNT).then_some((pad_idx, &rest[underscore_idx + 1..]))
}

/// Heap-allocated per-pad scalar bank for [`DrumMachineNode`] so `size_of::<DrumMachineNode>()`
/// stays well under the `1,024`-byte embedded node budget.
#[derive(Debug, Clone)]
pub struct DrumPadBank {
    /// Per-pad linear gain (`0.0..=4.0`).
    pub pad_gains: [f32; DRUM_PAD_COUNT],
    /// Per-pad stereo pan offset (`-1.0..=1.0`).
    pub pad_pans: [f32; DRUM_PAD_COUNT],
    /// Per-pad normalized pitch (`0.0..=1.5`).
    pub pad_pitches: [f32; DRUM_PAD_COUNT],
    /// Per-pad normalized decay (`0.0..=1.0`).
    pub pad_decays: [f32; DRUM_PAD_COUNT],
    /// Per-pad normalized tone (`0.0..=1.0`).
    pub pad_tones: [f32; DRUM_PAD_COUNT],
    /// Per-pad noise amount (`0.0..=1.0`).
    pub pad_noises: [f32; DRUM_PAD_COUNT],
    /// Per-pad compression drive (`0.0..=1.0`).
    pub pad_comps: [f32; DRUM_PAD_COUNT],
    /// Per-pad transient snap (`0.0..=1.0`).
    pub pad_snaps: [f32; DRUM_PAD_COUNT],
    /// Per-pad fine tune (`0.0..=1.0`).
    pub pad_fines: [f32; DRUM_PAD_COUNT],
    /// Per-pad choke group (`0.0..=16.0`).
    pub pad_chokes: [f32; DRUM_PAD_COUNT],
    /// Per-pad synthesis model index (`0.0..=13.0`).
    pub pad_models: [f32; DRUM_PAD_COUNT],
    /// Per-pad normalized sample slice start (`0.0..=1.0`).
    pub pad_slice_starts: [f32; DRUM_PAD_COUNT],
    /// Per-pad normalized sample slice length (`0.0..=1.0`).
    pub pad_slice_lens: [f32; DRUM_PAD_COUNT],
    /// Per-pad deterministic xorshift32 RNG states.
    pub pad_rng_states: [u32; DRUM_PAD_COUNT],
    /// Per-pad deterministic `analog_drift` hit counters.
    pub pad_drift_counters: [u32; DRUM_PAD_COUNT],
    /// Per-active-voice sampled `analog_drift` factors synchronized with `DrumMachineNode::voices`.
    pub voice_drifts: [DrumHitDriftFactors; super::MAX_DRUM_VOICE_SLOTS],
    /// Per-active-voice normalized trigger velocities (`[0.0, 1.0]`) synchronized with `DrumMachineNode::voices`.
    pub voice_vel_norms: [f32; super::MAX_DRUM_VOICE_SLOTS],
    /// Per-active-voice 3-pole post-drive anti-click filter states for driven kick/tom pads.
    pub voice_comp_lp: [[f32; 3]; super::MAX_DRUM_VOICE_SLOTS],
    /// Per-active-voice smoothed compression/drive amount (`[0.0, 1.0]`) synchronized with `DrumMachineNode::voices`.
    pub voice_comp_smooth: [f32; super::MAX_DRUM_VOICE_SLOTS],
    /// Per-active-sample sampled `analog_drift` factors synchronized with `DrumMachineNode::active_samples`.
    pub sample_drifts: [DrumHitDriftFactors; super::MAX_DRUM_SAMPLE_SLOTS],
}

impl Default for DrumPadBank {
    fn default() -> Self {
        let mut bank = Self {
            pad_gains: [DEFAULT_PAD_GAIN; DRUM_PAD_COUNT],
            pad_pans: [DEFAULT_PAD_PAN; DRUM_PAD_COUNT],
            pad_pitches: [DEFAULT_PAD_SCALAR; DRUM_PAD_COUNT],
            pad_decays: [DEFAULT_PAD_SCALAR; DRUM_PAD_COUNT],
            pad_tones: [DEFAULT_PAD_SCALAR; DRUM_PAD_COUNT],
            pad_noises: [DEFAULT_PAD_SCALAR; DRUM_PAD_COUNT],
            pad_comps: [0.0; DRUM_PAD_COUNT],
            pad_snaps: [0.0; DRUM_PAD_COUNT],
            pad_fines: [DEFAULT_PAD_SCALAR; DRUM_PAD_COUNT],
            pad_chokes: [0.0; DRUM_PAD_COUNT],
            pad_models: [0.0; DRUM_PAD_COUNT],
            pad_slice_starts: [0.0; DRUM_PAD_COUNT],
            pad_slice_lens: [DEFAULT_SLICE_LEN; DRUM_PAD_COUNT],
            pad_rng_states: super::initial_pad_rng_states(),
            pad_drift_counters: [0; DRUM_PAD_COUNT],
            voice_drifts: [DrumHitDriftFactors::UNITY; super::MAX_DRUM_VOICE_SLOTS],
            voice_vel_norms: [NOMINAL_VEL_NORM; super::MAX_DRUM_VOICE_SLOTS],
            voice_comp_lp: [[0.0; 3]; super::MAX_DRUM_VOICE_SLOTS],
            voice_comp_smooth: [0.0; super::MAX_DRUM_VOICE_SLOTS],
            sample_drifts: [DrumHitDriftFactors::UNITY; super::MAX_DRUM_SAMPLE_SLOTS],
        };
        for (idx, pad) in DEFAULT_PADS.iter().enumerate().take(DRUM_PAD_COUNT) {
            bank.pad_models[idx] = f32::from(pad.model as u8);
            bank.pad_pitches[idx] = pad.pitch;
            bank.pad_decays[idx] = pad.decay;
            bank.pad_chokes[idx] = default_pad_choke(idx);
        }
        bank.pad_snaps[PAD_IDX_SNARE] = DEFAULT_SNARE_SNAP;
        bank.pad_tones[PAD_IDX_TAMBOURINE] = DEFAULT_TAMBOURINE_TONE;
        bank
    }
}

/// Per-pad serialized synthesis and mixer parameters for [`DrumMachineNode`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PadParams {
    /// Per-pad linear gain (`0.0..=4.0`, default `1.0`).
    #[serde(default = "default_pad_gain")]
    pub gain: f32,
    /// Per-pad stereo pan offset (`-1.0..=1.0`, default `0.0`).
    #[serde(default)]
    pub pan: f32,
    /// The `pitch`.
    #[serde(default)]
    pub pitch: f32,
    /// The `decay`.
    #[serde(default)]
    pub decay: f32,
    /// The `tone`.
    #[serde(default)]
    pub tone: f32,
    /// The `noise`.
    #[serde(default)]
    pub noise: f32,
    /// The `comp`.
    #[serde(default)]
    pub comp: f32,
    /// The `snap`.
    #[serde(default)]
    pub snap: f32,
    /// The `fine`.
    #[serde(default)]
    pub fine: f32,
    /// The `choke`.
    #[serde(default)]
    pub choke: f32,
    /// `model` module.
    #[serde(default)]
    pub model: f32,
    /// The `slice_start`.
    #[serde(default)]
    pub slice_start: f32,
    /// The `slice_len`.
    #[serde(default = "default_slice_len")]
    pub slice_len: f32,
}

impl Default for PadParams {
    fn default() -> Self {
        Self {
            gain: DEFAULT_PAD_GAIN,
            pan: DEFAULT_PAD_PAN,
            pitch: DEFAULT_PAD_SCALAR,
            decay: DEFAULT_PAD_SCALAR,
            tone: DEFAULT_PAD_SCALAR,
            noise: DEFAULT_PAD_SCALAR,
            comp: 0.0,
            snap: 0.0,
            fine: DEFAULT_PAD_SCALAR,
            choke: 0.0,
            model: 0.0,
            slice_start: 0.0,
            slice_len: DEFAULT_SLICE_LEN,
        }
    }
}

fn default_pads() -> [PadParams; DRUM_PAD_COUNT] {
    DrumMachineState::default().pads
}

/// Serialized kit state for [`DrumMachineNode`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrumMachineState {
    /// Kit master tune (`0.0..=1.0`, default `0.5`).
    #[serde(default = "default_master_tune")]
    pub master_tune: f32,
    /// Kit master output gain (`0.0..=4.0`, default `1.0`).
    #[serde(default = "default_drum_gain")]
    pub gain: f32,
    /// Kit master stereo pan offset (`-1.0..=1.0`, default `0.0`).
    #[serde(default)]
    pub pan: f32,
    /// Kit stereo spread (`0.0..=2.0`, default `1.0`).
    #[serde(default = "default_kit_spread")]
    pub spread: f32,
    /// Deterministic per-pad hit-to-hit analog drift (`0.0..=1.0`, default `0.0`).
    #[serde(default)]
    pub analog_drift: f32,
    /// Deterministic PRNG / analog-drift seed (`0.0..=16_777_215.0`, default `0.0`).
    #[serde(default)]
    pub seed: f32,
    /// Per-pad synthesis and mixer parameters.
    #[serde(default = "default_pads")]
    pub pads: [PadParams; DRUM_PAD_COUNT],
}

impl Default for DrumMachineState {
    fn default() -> Self {
        Self {
            master_tune: DEFAULT_PAD_SCALAR,
            gain: DEFAULT_PAD_GAIN,
            pan: DEFAULT_PAD_PAN,
            spread: DEFAULT_KIT_SPREAD,
            analog_drift: 0.0,
            seed: 0.0,
            pads: core::array::from_fn(|idx| PadParams {
                pitch: DEFAULT_PADS[idx].pitch,
                decay: DEFAULT_PADS[idx].decay,
                tone: if idx == PAD_IDX_TAMBOURINE {
                    DEFAULT_TAMBOURINE_TONE
                } else {
                    DEFAULT_PAD_SCALAR
                },
                snap: if idx == PAD_IDX_SNARE {
                    DEFAULT_SNARE_SNAP
                } else {
                    0.0
                },
                choke: default_pad_choke(idx),
                model: f32::from(DEFAULT_PADS[idx].model as u8),
                ..PadParams::default()
            }),
        }
    }
}

impl DrumMachineState {
    fn apply_state_parameter(&mut self, name: &str, v: f32) {
        match name {
            "master_tune" => self.master_tune = v.clamp(0.0, 1.0),
            "gain" | "vol" | "volume" | "level" => self.gain = v.clamp(0.0, MAX_DRUM_GAIN),
            "pan" => self.pan = v.clamp(-1.0, 1.0),
            "spread" => self.spread = v.clamp(0.0, MAX_KIT_SPREAD),
            "analog_drift" => self.analog_drift = v.clamp(0.0, 1.0),
            "seed" => self.seed = v.clamp(0.0, MAX_DRUM_SEED),
            "type" | "model" | "kit" => {
                self.pads[0].model = v.clamp(0.0, MAX_DRUM_MODEL_INDEX);
            }
            "pitch" => {
                let delta = compute_kit_pitch_delta(v);
                for (idx, p) in self.pads.iter_mut().enumerate().take(DRUM_PAD_COUNT) {
                    p.pitch =
                        (DEFAULT_PADS[idx].pitch + delta).clamp(MIN_PITCH_CLAMP, MAX_PITCH_CLAMP);
                }
            }
            "decay" => {
                let c = v.clamp(0.0, 1.0);
                for p in &mut self.pads {
                    p.decay = c;
                }
            }
            "tone" | "brightness" => {
                let t = v.clamp(0.0, 1.0);
                for (idx, p) in self.pads.iter_mut().enumerate().take(DRUM_PAD_COUNT) {
                    if idx == PAD_IDX_TAMBOURINE && t >= TAMBOURINE_TONE_PRESERVE_MIN {
                        continue;
                    }
                    p.tone = t;
                }
            }
            "snap" | "punch" | "snappy" => {
                let c = v.clamp(0.0, 1.0);
                for p in &mut self.pads {
                    p.snap = c;
                }
            }
            "noise" => {
                let c = v.clamp(0.0, 1.0);
                for p in &mut self.pads {
                    p.noise = c;
                }
            }
            "comp" | "drive" => {
                let c = v.clamp(0.0, 1.0);
                for p in &mut self.pads {
                    p.comp = c;
                }
            }
            "fine" => {
                let c = v.clamp(0.0, 1.0);
                for p in &mut self.pads {
                    p.fine = c;
                }
            }
            "choke" => {
                let c = v.clamp(0.0, MAX_CHOKE_GROUP);
                for p in &mut self.pads {
                    p.choke = c;
                }
            }
            _ => {
                if let Some((pad_idx, suffix)) = parse_pad_param_key(name) {
                    self.apply_pad_param(pad_idx, suffix, v);
                }
            }
        }
    }

    fn apply_pad_param(&mut self, pad_idx: usize, suffix: &str, v: f32) {
        let param = &mut self.pads[pad_idx];
        match suffix {
            "gain" | "vol" | "volume" | "level" => param.gain = v.clamp(0.0, MAX_DRUM_GAIN),
            "pan" => param.pan = v.clamp(-1.0, 1.0),
            "pitch" => param.pitch = v.clamp(0.0, MAX_PITCH_CLAMP),
            "decay" => param.decay = v.clamp(0.0, 1.0),
            "tone" => param.tone = v.clamp(0.0, 1.0),
            "noise" => param.noise = v.clamp(0.0, 1.0),
            "comp" | "drive" => param.comp = v.clamp(0.0, 1.0),
            "snap" => param.snap = v.clamp(0.0, 1.0),
            "fine" => param.fine = v.clamp(0.0, 1.0),
            "choke" => param.choke = v.clamp(0.0, MAX_CHOKE_GROUP),
            "model" => param.model = v.clamp(0.0, MAX_DRUM_MODEL_INDEX),
            "slice_start" => param.slice_start = v.clamp(0.0, 1.0),
            "slice_len" => param.slice_len = v.clamp(0.0, 1.0),
            _ => {}
        }
    }

    #[must_use]
    fn read_state_parameter(&self, name: &str) -> Option<f32> {
        let scalar = match name {
            "master_tune" => Some(self.master_tune),
            "gain" | "vol" | "volume" | "level" => Some(self.gain),
            "pan" => Some(self.pan),
            "spread" => Some(self.spread),
            "analog_drift" => Some(self.analog_drift),
            "seed" => Some(self.seed),
            "type" | "model" | "kit" => Some(self.pads[0].model),
            "pitch" => Some(self.pads[0].pitch),
            "decay" => Some(self.pads[0].decay),
            "tone" | "brightness" => Some(self.pads[0].tone),
            "snap" | "punch" | "snappy" => Some(self.pads[0].snap),
            "noise" => Some(self.pads[0].noise),
            "comp" | "drive" => Some(self.pads[0].comp),
            "fine" => Some(self.pads[0].fine),
            "choke" => Some(self.pads[0].choke),
            _ => None,
        };
        if scalar.is_some() {
            return scalar;
        }
        let (pad_idx, suffix) = parse_pad_param_key(name)?;
        let param = &self.pads[pad_idx];
        Some(match suffix {
            "gain" | "vol" | "volume" | "level" => param.gain,
            "pan" => param.pan,
            "pitch" => param.pitch,
            "decay" => param.decay,
            "tone" => param.tone,
            "noise" => param.noise,
            "comp" | "drive" => param.comp,
            "snap" => param.snap,
            "fine" => param.fine,
            "choke" => param.choke,
            "model" => param.model,
            "slice_start" => param.slice_start,
            "slice_len" => param.slice_len,
            _ => return None,
        })
    }
}

crate::impl_node_state!(DrumMachineState, "Drum Machine", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            "gain" | "vol" | "volume" | "level" => Some(FAST_IDX_GAIN),
            "pan" => Some(FAST_IDX_PAN),
            "spread" => Some(FAST_IDX_SPREAD),
            "master_tune" => Some(FAST_IDX_MASTER_TUNE),
            "analog_drift" => Some(FAST_IDX_ANALOG_DRIFT),
            "seed" => Some(FAST_IDX_SEED),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        if !value.is_finite() {
            return;
        }
        match idx {
            FAST_IDX_GAIN => self.gain = value.clamp(0.0, MAX_DRUM_GAIN),
            FAST_IDX_PAN => self.pan = value.clamp(-1.0, 1.0),
            FAST_IDX_SPREAD => self.spread = value.clamp(0.0, MAX_KIT_SPREAD),
            FAST_IDX_MASTER_TUNE => self.master_tune = value.clamp(0.0, 1.0),
            FAST_IDX_ANALOG_DRIFT => self.analog_drift = value.clamp(0.0, 1.0),
            FAST_IDX_SEED => self.seed = value.clamp(0.0, MAX_DRUM_SEED),
            _ => {}
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        match idx {
            FAST_IDX_GAIN => Some(self.gain),
            FAST_IDX_PAN => Some(self.pan),
            FAST_IDX_SPREAD => Some(self.spread),
            FAST_IDX_MASTER_TUNE => Some(self.master_tune),
            FAST_IDX_ANALOG_DRIFT => Some(self.analog_drift),
            FAST_IDX_SEED => Some(self.seed),
            _ => None,
        }
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control().filter(|v| v.is_finite()) {
            self.apply_state_parameter(name, v);
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        self.read_state_parameter(name).map(DataValue::Control)
    }
});

impl DrumMachineNode {
    /// Hydrates `self` from `state`, sanitizing `NaN` / `±Inf` and clamping every kit and
    /// per-pad parameter to its valid DSP domain.
    pub fn apply_drum_machine_state(&mut self, state: &DrumMachineState) {
        self.master_tune = sanitize_clamped(state.master_tune, DEFAULT_PAD_SCALAR, 0.0, 1.0);
        self.gain = sanitize_clamped(state.gain, DEFAULT_PAD_GAIN, 0.0, MAX_DRUM_GAIN);
        self.pan = sanitize_clamped(state.pan, DEFAULT_PAD_PAN, -1.0, 1.0);
        self.spread = sanitize_clamped(state.spread, DEFAULT_KIT_SPREAD, 0.0, MAX_KIT_SPREAD);
        self.analog_drift = sanitize_clamped(state.analog_drift, 0.0, 0.0, 1.0);
        self.seed = sanitize_clamped(state.seed, 0.0, 0.0, MAX_DRUM_SEED);
        let bank = &mut *self.pad_bank;
        for (i, (p, default_pad)) in state.pads.iter().zip(DEFAULT_PADS.iter()).enumerate() {
            let default_tone = if i == PAD_IDX_TAMBOURINE {
                DEFAULT_TAMBOURINE_TONE
            } else {
                DEFAULT_PAD_SCALAR
            };
            let default_snap = if i == PAD_IDX_SNARE {
                DEFAULT_SNARE_SNAP
            } else {
                0.0
            };
            bank.pad_gains[i] = sanitize_clamped(p.gain, DEFAULT_PAD_GAIN, 0.0, MAX_DRUM_GAIN);
            bank.pad_pans[i] = sanitize_clamped(p.pan, DEFAULT_PAD_PAN, -1.0, 1.0);
            bank.pad_pitches[i] =
                sanitize_clamped(p.pitch, default_pad.pitch, 0.0, MAX_PITCH_CLAMP);
            bank.pad_decays[i] = sanitize_clamped(p.decay, default_pad.decay, 0.0, 1.0);
            bank.pad_tones[i] = sanitize_clamped(p.tone, default_tone, 0.0, 1.0);
            bank.pad_noises[i] = sanitize_clamped(p.noise, DEFAULT_PAD_SCALAR, 0.0, 1.0);
            bank.pad_comps[i] = sanitize_clamped(p.comp, 0.0, 0.0, 1.0);
            bank.pad_snaps[i] = sanitize_clamped(p.snap, default_snap, 0.0, 1.0);
            bank.pad_fines[i] = sanitize_clamped(p.fine, DEFAULT_PAD_SCALAR, 0.0, 1.0);
            bank.pad_chokes[i] =
                sanitize_clamped(p.choke, default_pad_choke(i), 0.0, MAX_CHOKE_GROUP);
            bank.pad_models[i] = sanitize_clamped(
                p.model,
                f32::from(default_pad.model as u8),
                0.0,
                MAX_DRUM_MODEL_INDEX,
            );
            bank.pad_slice_starts[i] = sanitize_clamped(p.slice_start, 0.0, 0.0, 1.0);
            bank.pad_slice_lens[i] = sanitize_clamped(p.slice_len, DEFAULT_SLICE_LEN, 0.0, 1.0);
        }
    }
    pub(super) fn set_articulation_param(art: &mut DrumPadArticulation, key: &str, v: f32) -> bool {
        match key {
            "vel_curve" => art.velocity_matrix.vel_curve = v.clamp(-1.0, 1.0),
            "vel_to_amp" => art.velocity_matrix.vel_to_amp = v.clamp(0.0, 1.0),
            "vel_to_cutoff" | "vel_to_cutoff_st" => {
                art.velocity_matrix.vel_to_cutoff_st =
                    v.clamp(-MAX_CUTOFF_SEMITONES, MAX_CUTOFF_SEMITONES);
            }
            "vel_to_filter_env" => art.velocity_matrix.vel_to_filter_env = v.clamp(-1.0, 1.0),
            "vel_to_attack" => art.velocity_matrix.vel_to_attack = v.clamp(-1.0, 1.0),
            "vel_to_sample_offset" => {
                art.velocity_matrix.vel_to_sample_offset = v.clamp(0.0, MAX_SAMPLE_OFFSET);
            }
            "release_vel_to_release" => {
                art.velocity_matrix.release_vel_to_release = v.clamp(-1.0, 1.0);
            }
            "rr_mode" | "round_robin" => art.rr_mode = RoundRobinMode::from_f32(v),
            _ => return false,
        }
        true
    }

    #[must_use]
    pub(super) fn get_articulation_param(art: &DrumPadArticulation, key: &str) -> Option<f32> {
        Some(match key {
            "vel_curve" => art.velocity_matrix.vel_curve,
            "vel_to_amp" => art.velocity_matrix.vel_to_amp,
            "vel_to_cutoff" | "vel_to_cutoff_st" => art.velocity_matrix.vel_to_cutoff_st,
            "vel_to_filter_env" => art.velocity_matrix.vel_to_filter_env,
            "vel_to_attack" => art.velocity_matrix.vel_to_attack,
            "vel_to_sample_offset" => art.velocity_matrix.vel_to_sample_offset,
            "release_vel_to_release" => art.velocity_matrix.release_vel_to_release,
            "rr_mode" | "round_robin" => f32::from(art.rr_mode as u8),
            _ => return None,
        })
    }

    fn set_pad_parameter(&mut self, pad_idx: usize, suffix: &str, v: f32) {
        if Self::set_articulation_param(&mut self.pad_articulations[pad_idx], suffix, v) {
            return;
        }
        let bank = &mut *self.pad_bank;
        match suffix {
            "gain" | "vol" | "volume" | "level" => {
                bank.pad_gains[pad_idx] = v.clamp(0.0, MAX_DRUM_GAIN);
            }
            "pan" => bank.pad_pans[pad_idx] = v.clamp(-1.0, 1.0),
            "pitch" => bank.pad_pitches[pad_idx] = v.clamp(0.0, MAX_PITCH_CLAMP),
            "decay" => bank.pad_decays[pad_idx] = v.clamp(0.0, 1.0),
            "tone" => bank.pad_tones[pad_idx] = v.clamp(0.0, 1.0),
            "noise" => bank.pad_noises[pad_idx] = v.clamp(0.0, 1.0),
            "comp" | "drive" => bank.pad_comps[pad_idx] = v.clamp(0.0, 1.0),
            "snap" => bank.pad_snaps[pad_idx] = v.clamp(0.0, 1.0),
            "fine" => bank.pad_fines[pad_idx] = v.clamp(0.0, 1.0),
            "choke" => bank.pad_chokes[pad_idx] = v.clamp(0.0, MAX_CHOKE_GROUP),
            "model" => bank.pad_models[pad_idx] = v.clamp(0.0, MAX_DRUM_MODEL_INDEX),
            "slice_start" => bank.pad_slice_starts[pad_idx] = v.clamp(0.0, 1.0),
            "slice_len" => bank.pad_slice_lens[pad_idx] = v.clamp(0.0, 1.0),
            _ => {}
        }
    }

    #[must_use]
    fn get_pad_parameter(&self, pad_idx: usize, suffix: &str) -> Option<f32> {
        if let Some(v) = Self::get_articulation_param(&self.pad_articulations[pad_idx], suffix) {
            return Some(v);
        }
        let bank = &*self.pad_bank;
        Some(match suffix {
            "gain" | "vol" | "volume" | "level" => bank.pad_gains[pad_idx],
            "pan" => bank.pad_pans[pad_idx],
            "pitch" => bank.pad_pitches[pad_idx],
            "decay" => bank.pad_decays[pad_idx],
            "tone" => bank.pad_tones[pad_idx],
            "noise" => bank.pad_noises[pad_idx],
            "comp" | "drive" => bank.pad_comps[pad_idx],
            "snap" => bank.pad_snaps[pad_idx],
            "fine" => bank.pad_fines[pad_idx],
            "choke" => bank.pad_chokes[pad_idx],
            "model" => bank.pad_models[pad_idx],
            "slice_start" => bank.pad_slice_starts[pad_idx],
            "slice_len" => bank.pad_slice_lens[pad_idx],
            _ => return None,
        })
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: DataValue) {
        let Some(v) = value.as_control().filter(|v| v.is_finite()) else {
            return;
        };
        if name == "master_tune" {
            self.master_tune = v.clamp(0.0, 1.0);
        } else if matches!(name, "type" | "model" | "kit") {
            self.pad_bank.pad_models[0] = v.clamp(0.0, MAX_DRUM_MODEL_INDEX);
        } else if matches!(name, "gain" | "vol" | "volume" | "level") {
            self.gain = v.clamp(0.0, MAX_DRUM_GAIN);
        } else if name == "pan" {
            self.pan = v.clamp(-1.0, 1.0);
        } else if name == "spread" {
            self.spread = v.clamp(0.0, MAX_KIT_SPREAD);
        } else if name == "analog_drift" {
            self.analog_drift = v.clamp(0.0, 1.0);
        } else if name == "seed" {
            self.seed = v.clamp(0.0, MAX_DRUM_SEED);
        } else if Self::get_articulation_param(&self.pad_articulations[0], name).is_some() {
            for art in &mut *self.pad_articulations {
                Self::set_articulation_param(art, name, v);
            }
        } else if name == "pitch" {
            let delta = compute_kit_pitch_delta(v);
            for (idx, p) in self
                .pad_bank
                .pad_pitches
                .iter_mut()
                .enumerate()
                .take(DRUM_PAD_COUNT)
            {
                *p = (DEFAULT_PADS[idx].pitch + delta).clamp(MIN_PITCH_CLAMP, MAX_PITCH_CLAMP);
            }
        } else if name == "decay" {
            self.pad_bank.pad_decays.fill(v.clamp(0.0, 1.0));
        } else if matches!(name, "tone" | "brightness") {
            let t = v.clamp(0.0, 1.0);
            for (idx, pad_tone) in self
                .pad_bank
                .pad_tones
                .iter_mut()
                .enumerate()
                .take(DRUM_PAD_COUNT)
            {
                if idx == PAD_IDX_TAMBOURINE && t >= TAMBOURINE_TONE_PRESERVE_MIN {
                    continue;
                }
                *pad_tone = t;
            }
        } else if matches!(name, "snap" | "punch" | "snappy") {
            self.pad_bank.pad_snaps.fill(v.clamp(0.0, 1.0));
        } else if name == "noise" {
            self.pad_bank.pad_noises.fill(v.clamp(0.0, 1.0));
        } else if matches!(name, "comp" | "drive") {
            self.pad_bank.pad_comps.fill(v.clamp(0.0, 1.0));
        } else if name == "fine" {
            self.pad_bank.pad_fines.fill(v.clamp(0.0, 1.0));
        } else if name == "choke" {
            self.pad_bank.pad_chokes.fill(v.clamp(0.0, MAX_CHOKE_GROUP));
        } else if let Some((pad_idx, suffix)) = parse_pad_param_key(name) {
            self.set_pad_parameter(pad_idx, suffix, v);
        }
    }

    #[must_use]
    pub fn extra_parameters_impl(&self) -> Vec<crate::graph::ParameterDefinition> {
        use crate::graph::ParameterDefinition;
        let drum_types = DrumModel::ALL
            .into_iter()
            .map(|m| alloc::string::String::from(m.tag()))
            .collect();
        vec![
            ParameterDefinition::new_enum("type", "Drum Type", drum_types, 0),
            ParameterDefinition::new("pan", "Pan", -1.0, 1.0, 0.0),
            ParameterDefinition::new("pitch", "Pitch", 0.0, 1.5, 0.5),
            ParameterDefinition::new("decay", "Decay", 0.0, 1.0, 0.5),
            ParameterDefinition::new("tone", "Tone", 0.0, 1.0, 0.5),
            ParameterDefinition::new("snap", "Snap", 0.0, 1.0, 0.0),
            ParameterDefinition::new("punch", "Punch", 0.0, 1.0, 0.0),
            ParameterDefinition::new("brightness", "Brightness", 0.0, 1.0, 0.5),
            ParameterDefinition::new("spread", "Spread", 0.0, MAX_KIT_SPREAD, DEFAULT_KIT_SPREAD),
            ParameterDefinition::new("master_tune", "Master Tune", 0.0, 1.0, 0.5),
            ParameterDefinition::new("analog_drift", "Analog Drift", 0.0, 1.0, 0.0),
            ParameterDefinition::new("drive", "Drive", 0.0, 1.0, 0.0),
            ParameterDefinition::new("seed", "Seed", 0.0, MAX_DRUM_SEED, 0.0),
        ]
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<DataValue> {
        let bank = &*self.pad_bank;
        let scalar = match name {
            "master_tune" => Some(self.master_tune),
            "type" | "model" | "kit" => Some(bank.pad_models[0]),
            "gain" | "vol" | "volume" | "level" => Some(self.gain),
            "pan" => Some(self.pan),
            "spread" => Some(self.spread),
            "analog_drift" => Some(self.analog_drift),
            "seed" => Some(self.seed),
            "pitch" => Some(bank.pad_pitches[0]),
            "decay" => Some(bank.pad_decays[0]),
            "tone" | "brightness" => Some(bank.pad_tones[0]),
            "snap" | "punch" | "snappy" => Some(bank.pad_snaps[0]),
            "noise" => Some(bank.pad_noises[0]),
            "comp" | "drive" => Some(bank.pad_comps[0]),
            "fine" => Some(bank.pad_fines[0]),
            "choke" => Some(bank.pad_chokes[0]),
            _ => Self::get_articulation_param(&self.pad_articulations[0], name),
        };
        if let Some(v) = scalar {
            return Some(DataValue::Control(v));
        }
        let (pad_idx, suffix) = parse_pad_param_key(name)?;
        self.get_pad_parameter(pad_idx, suffix)
            .map(DataValue::Control)
    }
}
