use alloc::{boxed::Box, vec::Vec};
use core::fmt::Debug;

use audio_engine_macros::audio_node;
use hashbrown::HashMap;

mod params;
mod render;
pub mod sample_articulation;
pub use params::{DrumMachineState, DrumPadBank, PadParams};
use render::{DrumMixRouteCtx, DrumRenderScratch, DrumSliceRenderCtx};
pub use sample_articulation::{
    DrumPadArticulation, DrumSampleLayer, RoundRobinMode, TriggeredDrumLayer, TriggeredDrumLayers,
    compute_velocity_xfade_weight, select_round_robin,
};

use crate::{
    constants::DRUM_PAD_COUNT,
    dsp::{
        DrumHitDriftFactors, DrumModel, DrumVoice, compute_drum_hit_drift_seeded,
        velocity_matrix::VelocityMatrix,
    },
    events::MidiEvent,
    graph::{AudioBufferPool, ProcessContext},
};

pub const PAD_IDX_KICK: usize = 0;
/// Default `spread`: each pad sits at its `DEFAULT_PAD_PANS` kit position.
pub const DEFAULT_KIT_SPREAD: f32 = 1.0;
/// Upper bound of `spread` (pad positions scaled to twice their default kit width).
pub const MAX_KIT_SPREAD: f32 = 2.0;
/// Maximum simultaneous active (non-releasing) synth voices for [`DrumMachineNode`].
pub const MAX_DRUM_SYNTH_VOICES: usize = if cfg!(any(
    target_os = "none",
    all(feature = "embedded-dsp", not(test))
)) {
    16
} else {
    32
};
/// Pre-allocated synth voice + fast-fade slot capacity (`0` RT heap reallocations).
pub const MAX_DRUM_VOICE_SLOTS: usize = MAX_DRUM_SYNTH_VOICES * 2;
/// Maximum simultaneous active (non-fading) sample playbacks for [`DrumMachineNode`].
pub const MAX_DRUM_ACTIVE_SAMPLES: usize = if cfg!(any(
    target_os = "none",
    all(feature = "embedded-dsp", not(test))
)) {
    DRUM_PAD_COUNT * 2
} else {
    DRUM_PAD_COUNT * 4
};
/// Pre-allocated sample playback + fast-fade slot capacity (`0` RT heap reallocations).
pub const MAX_DRUM_SAMPLE_SLOTS: usize = MAX_DRUM_ACTIVE_SAMPLES * 2;
pub(super) const MAX_PAD_GAIN: f32 = 4.0;
pub(super) const ZERO_GAIN: f32 = 0.0;
pub(super) const UNITY_GAIN: f32 = 1.0;
pub(super) const UNITY_GAIN_EPS: f32 = 1.0e-6;
pub(super) const SMOOTHER_EPS: f32 = 1.0e-5;
pub(super) const SMOOTHER_ALPHA: f32 = 0.025;
pub(super) const MIN_PAN_CLAMP: f32 = -1.0;
pub(super) const MAX_PAN_CLAMP: f32 = 1.0;
pub(super) const NOMINAL_VEL_NORM: f32 = 0.80;
pub(super) const MAX_DRUM_SEED: f32 = 16_777_215.0;
/// Default interleaved channel count when `GraphMessage::LoadSample` omits `channels`.
const DEFAULT_LOAD_CHANNELS: usize = 1;
/// Pre-allocated entry count for `samples` / `sample_channels` maps (16 pads + aliases, 0 RT allocs).
const SAMPLE_MAP_PREALLOC_CAPACITY: usize = 32;
const BASE_PAD_RNG_SEED: u32 = 0x9E37_79B9;
const PAD_RNG_MIX_PRIME: u32 = 0x85EB_CA6B;
const USER_SEED_MIX_PRIME: u32 = 0x517C_C1B7;
const XORSHIFT_SHL_A: u32 = 13;
const XORSHIFT_SHR_B: u32 = 17;
const XORSHIFT_SHL_C: u32 = 5;
const NOTE_SEED_MIX: u32 = 2_654_435_761;

#[must_use]
const fn initial_pad_rng_states() -> [u32; DRUM_PAD_COUNT] {
    let mut states = [BASE_PAD_RNG_SEED; DRUM_PAD_COUNT];
    let mut idx = 1;
    while idx < DRUM_PAD_COUNT {
        states[idx] = (BASE_PAD_RNG_SEED ^ (idx as u32).wrapping_mul(PAD_RNG_MIX_PRIME)) | 1;
        idx += 1;
    }
    states
}

#[must_use]
const fn step_xorshift32(mut state: u32) -> u32 {
    if state == 0 {
        state = BASE_PAD_RNG_SEED;
    }
    state ^= state << XORSHIFT_SHL_A;
    state ^= state >> XORSHIFT_SHR_B;
    state ^= state << XORSHIFT_SHL_C;
    state
}
/// Built-in stereo position of each pad, scaled by `spread` and offset by `pan`.
const DEFAULT_PAD_PANS: [f32; DRUM_PAD_COUNT] = [
    0.0,   // Pad 0: Kick (dead center)
    0.0,   // Pad 1: Snare (dead center)
    -0.32, // Pad 2: Closed Hi-Hat (left)
    0.32,  // Pad 3: Open Hi-Hat (right, symmetric with Closed Hi-Hat)
    -0.18, // Pad 4: Clap (slightly left)
    0.24,  // Pad 5: Crash (right)
    -0.40, // Pad 6: Ride (left)
    0.40,  // Pad 7: Cowbell (right)
    -0.26, // Pad 8: High Tom (left)
    0.0,   // Pad 9: Mid Tom (center)
    0.26,  // Pad 10: Low Tom (right)
    -0.22, // Pad 11: Conga (slightly left)
    0.22,  // Pad 12: Bongo (slightly right)
    -0.34, // Pad 13: Shaker (left)
    -0.38, // Pad 14: Tambourine (left-wide)
    0.36,  // Pad 15: Guiro (right-wide)
];
pub const PAD_IDX_SNARE: usize = 1;
pub const PAD_IDX_CLOSED_HAT: usize = 2;
pub const PAD_IDX_OPEN_HAT: usize = 3;
pub const PAD_IDX_CLAP: usize = 4;
pub const PAD_IDX_CRASH: usize = 5;
pub const PAD_IDX_RIDE: usize = 6;
pub const PAD_IDX_COWBELL: usize = 7;
pub const PAD_IDX_TOM_1: usize = 8;
pub const PAD_IDX_TOM_2: usize = 9;
pub const PAD_IDX_TOM_3: usize = 10;
pub const PAD_IDX_TOM_4: usize = 11;
pub const PAD_IDX_TOM_5: usize = 12;
pub const PAD_IDX_TOM_6: usize = 13;
pub const PAD_IDX_TAMBOURINE: usize = 14;
pub const PAD_IDX_SPLASH: usize = 15;

pub const NOTE_KICK: u8 = 36;
pub const NOTE_SNARE: u8 = 38;
pub const NOTE_CLAP: u8 = 39;
pub const NOTE_TOM_1: u8 = 41;
pub const NOTE_CLOSED_HAT_1: u8 = 42;
pub const NOTE_TOM_2: u8 = 43;
pub const NOTE_CLOSED_HAT_2: u8 = 44;
pub const NOTE_TOM_3: u8 = 45;
pub const NOTE_OPEN_HAT: u8 = 46;
pub const NOTE_TOM_4: u8 = 47;
pub const NOTE_TOM_5: u8 = 48;
pub const NOTE_CRASH: u8 = 49;
pub const NOTE_TOM_6: u8 = 50;
pub const NOTE_RIDE: u8 = 51;
pub const NOTE_RIDE_BELL: u8 = 53;
pub const NOTE_TAMBOURINE: u8 = 54;
pub const NOTE_SPLASH: u8 = 55;
pub const NOTE_COWBELL: u8 = 56;

/// Active voice playback tuple: (voice, `delay_frames`, note, velocity)
pub type ActiveDrumVoice = (DrumVoice, usize, u8, f32);

/// Active sample playback tracker (zero-allocation, zero Arc cloning).
#[derive(Debug, Clone, Copy)]
pub struct ActiveDrumSample {
    pub note: u8,
    pub pad_idx: usize,
    pub layer_idx: Option<usize>,
    pub slice_start_pos: usize,
    pub start_pos: usize,
    pub frac_pos: f64,
    pub(crate) frac_pos_q32: u32,
    pub(crate) synced_frac_bits: u64,
    pub delay_frames: usize,
    pub velocity: f32,
    pub lp_cutoff_hz: f32,
    pub lp_state: f32,
    pub decay_mult: f32,
    pub fading: bool,
    pub fade_gain: f32,
    pub fade_step: f32,
    pub comp_smooth: f32,
}

/// A drum machine that synthesizes sounds in real-time upon trigger.
#[audio_node]
#[node(
    name = "DrumMachine",
    doc = "docs/modules/drum_machine.md",
    leading = "variant",
    source,
    manual_state,
    manual_process
)]
#[inputs(
    midi(Midi, required, doc = "MIDI Input"),
    gain(
        Audio,
        Control,
        default = 1.0,
        min = 0.0,
        max = 4.0,
        doc = "Drum kit master output gain"
    )
)]
#[group(name = "padcv", count = "16")]
#[group_ports(
    gain(Audio, prefix = "pad_gain", doc = "Pad Gain CV"),
    pan(Audio, prefix = "pad_pan", doc = "Pad Pan CV"),
    pitch(Audio, prefix = "pad_pitch", doc = "Pad Pitch CV"),
    decay(Audio, prefix = "pad_decay", doc = "Pad Decay CV"),
    tone(Audio, prefix = "pad_tone", doc = "Pad Tone CV")
)]
#[outputs(
    out(Audio, required, doc = "Drum mix output."),
    pad(Audio, count = "16", doc = "Individual pad outputs.")
)]
pub struct DrumMachineNode {
    /// Active voices: (voice, `delay_frames`, note, velocity)
    voices: Vec<ActiveDrumVoice>,
    /// Sample storage: Note -> Audio Data (zero-copy `Arc`, interleaved when `sample_channels[note] > 1`).
    samples: HashMap<u8, alloc::sync::Arc<Vec<f32>>>,
    /// Interleaved channel count per loaded note (absent implies `1` / mono).
    sample_channels: HashMap<u8, core::num::NonZeroU8>,
    /// Per-pad multi-velocity and round-robin sample articulation.
    pub pad_articulations: Box<[DrumPadArticulation; DRUM_PAD_COUNT]>,
    /// Heap-allocated per-pad scalar bank keeping `size_of::<DrumMachineNode>() < 1024`.
    pub pad_bank: Box<DrumPadBank>,
    /// Active sample playbacks
    active_samples: Vec<ActiveDrumSample>,
    /// Scratch for finished voices (avoids allocation)
    finished_indices_scratch: Vec<usize>,
    /// Scratch for finished samples (avoids allocation)
    finished_samples_scratch: Vec<usize>,
    pub pending_midi: Vec<crate::events::TimedMidiEvent>,
    render_scratch: Option<Box<DrumRenderScratch>>,

    // Engine State Parameters
    pub sample_rate: f32,

    pub master_tune: f32,
    pub gain: f32,
    pub pan: f32,
    /// Scale of the built-in pad stereo spread (`0` = all pads at `pan`, `1` = default kit width).
    pub spread: f32,
    /// Deterministic per-pad hit-to-hit analog component tolerance drift (`0.0..=1.0`, default `0.0`).
    pub analog_drift: f32,
    /// Deterministic PRNG / analog-drift seed (`0.0..=16_777_215.0`, default `0.0`).
    pub seed: f32,
    pub smoothed_gain: f32,
    pub smoothed_pan: f32,
    pub smoother_initialized: bool,
}
impl core::ops::Deref for DrumMachineNode {
    type Target = DrumPadBank;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.pad_bank
    }
}
impl core::ops::DerefMut for DrumMachineNode {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.pad_bank
    }
}
impl core::fmt::Debug for DrumMachineNode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DrumMachineNode")
            .field("voices", &self.voices.len())
            .field("active_samples", &self.active_samples.len())
            .finish_non_exhaustive()
    }
}
impl Default for DrumMachineNode {
    fn default() -> Self {
        Self {
            voices: Vec::with_capacity(MAX_DRUM_VOICE_SLOTS),
            samples: HashMap::with_capacity(SAMPLE_MAP_PREALLOC_CAPACITY),
            sample_channels: HashMap::with_capacity(SAMPLE_MAP_PREALLOC_CAPACITY),
            pad_articulations: Box::new(core::array::from_fn(|_| DrumPadArticulation::default())),
            pad_bank: Box::default(),
            active_samples: Vec::with_capacity(MAX_DRUM_SAMPLE_SLOTS),
            finished_indices_scratch: Vec::with_capacity(MAX_DRUM_VOICE_SLOTS),
            finished_samples_scratch: Vec::with_capacity(MAX_DRUM_SAMPLE_SLOTS),
            pending_midi: Vec::with_capacity(64),
            render_scratch: Some(Box::new(DrumRenderScratch::new())),
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,

            master_tune: 0.5,
            gain: 1.0,
            pan: 0.0,
            spread: DEFAULT_KIT_SPREAD,
            analog_drift: 0.0,
            seed: 0.0,
            smoothed_gain: 1.0,
            smoothed_pan: 0.0,
            smoother_initialized: false,
        }
    }
}
impl DrumMachineNode {
    /// `new(sample_rate` function.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub const fn set_sample_rate(&mut self, sample_rate: f32) {
        self.sample_rate = sample_rate;
    }

    pub const fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        self.set_sample_rate(crate::fast_math::sample_rate_f32(sample_rate));
    }

    pub fn handle_midi_event_impl(&mut self, event: crate::events::TimedMidiEvent) {
        self.pending_midi.push(event);
    }

    #[must_use]
    pub const fn pad_for_note(note: u8) -> Option<usize> {
        match note {
            35 | NOTE_KICK => Some(PAD_IDX_KICK),
            37 | NOTE_SNARE | 40 => Some(PAD_IDX_SNARE),
            NOTE_CLOSED_HAT_1 | NOTE_CLOSED_HAT_2 | 69 | 70 => Some(PAD_IDX_CLOSED_HAT),
            NOTE_OPEN_HAT => Some(PAD_IDX_OPEN_HAT),
            NOTE_CLAP | 73..=75 => Some(PAD_IDX_CLAP),
            NOTE_RIDE_BELL | NOTE_TAMBOURINE => Some(PAD_IDX_TAMBOURINE),
            NOTE_SPLASH => Some(PAD_IDX_SPLASH),
            NOTE_COWBELL | 76 | 77 => Some(PAD_IDX_COWBELL),
            NOTE_CRASH => Some(PAD_IDX_CRASH),
            NOTE_RIDE => Some(PAD_IDX_RIDE),
            NOTE_TOM_1 | 60 | 62 => Some(PAD_IDX_TOM_1),
            NOTE_TOM_2 | 61 | 63 => Some(PAD_IDX_TOM_2),
            NOTE_TOM_3 | 64 => Some(PAD_IDX_TOM_3),
            NOTE_TOM_4 => Some(PAD_IDX_TOM_4),
            NOTE_TOM_5 => Some(PAD_IDX_TOM_5),
            NOTE_TOM_6 => Some(PAD_IDX_TOM_6),
            _ => None,
        }
    }

    fn push_or_evict_sample(&mut self, sample: ActiveDrumSample, drift: DrumHitDriftFactors) {
        let sample_rate = self.sample_rate;
        let non_fading = self.active_samples.iter().filter(|s| !s.fading).count();
        if non_fading >= MAX_DRUM_ACTIVE_SAMPLES
            && let Some(victim) = self.active_samples.iter_mut().find(|s| !s.fading)
        {
            victim.begin_fade_out(sample_rate);
        }
        if let Some(idle_idx) = self
            .active_samples
            .iter()
            .position(|s| s.fading && s.fade_gain <= ZERO_GAIN)
        {
            let prev_len = self.active_samples.len();
            self.active_samples.remove(idle_idx);
            self.pad_bank
                .sample_drifts
                .copy_within((idle_idx + 1)..prev_len, idle_idx);
            let slot = self.active_samples.len();
            self.active_samples.push(sample);
            self.pad_bank.sample_drifts[slot] = drift;
            return;
        }
        if self.active_samples.len() < MAX_DRUM_SAMPLE_SLOTS {
            let slot = self.active_samples.len();
            self.active_samples.push(sample);
            self.pad_bank.sample_drifts[slot] = drift;
            return;
        }
        let evict_idx = self
            .active_samples
            .iter()
            .enumerate()
            .filter(|(_, s)| s.fading)
            .min_by(|(_, a), (_, b)| a.fade_gain.total_cmp(&b.fade_gain))
            .map_or(0, |(idx, _)| idx);
        let prev_len = self.active_samples.len();
        self.active_samples.remove(evict_idx);
        self.pad_bank
            .sample_drifts
            .copy_within((evict_idx + 1)..prev_len, evict_idx);
        let slot = self.active_samples.len();
        self.active_samples.push(sample);
        self.pad_bank.sample_drifts[slot] = drift;
    }

    fn push_or_evict_voice(
        &mut self,
        entry: ActiveDrumVoice,
        drift: DrumHitDriftFactors,
        vel_norm: f32,
        init_comp: f32,
    ) {
        let sample_rate = self.sample_rate;
        let non_releasing = self
            .voices
            .iter()
            .filter(|(v, ..)| v.amp_env().state != crate::dsp::envelope::EnvelopeState::Release)
            .count();
        if non_releasing >= MAX_DRUM_SYNTH_VOICES
            && let Some((victim, ..)) = self
                .voices
                .iter_mut()
                .find(|(v, ..)| v.amp_env().state != crate::dsp::envelope::EnvelopeState::Release)
        {
            victim.choke(sample_rate);
        }
        if let Some(idle_idx) = self.voices.iter().position(|(v, ..)| v.is_idle()) {
            let prev_len = self.voices.len();
            self.voices.remove(idle_idx);
            self.pad_bank
                .voice_drifts
                .copy_within((idle_idx + 1)..prev_len, idle_idx);
            self.pad_bank
                .voice_vel_norms
                .copy_within((idle_idx + 1)..prev_len, idle_idx);
            self.pad_bank
                .voice_comp_lp
                .copy_within((idle_idx + 1)..prev_len, idle_idx);
            self.pad_bank
                .voice_comp_smooth
                .copy_within((idle_idx + 1)..prev_len, idle_idx);
            let slot = self.voices.len();
            self.voices.push(entry);
            self.pad_bank.voice_drifts[slot] = drift;
            self.pad_bank.voice_vel_norms[slot] = vel_norm;
            self.pad_bank.voice_comp_lp[slot] = [0.0; 3];
            self.pad_bank.voice_comp_smooth[slot] = init_comp;
            return;
        }
        if self.voices.len() < MAX_DRUM_VOICE_SLOTS {
            let slot = self.voices.len();
            self.voices.push(entry);
            self.pad_bank.voice_drifts[slot] = drift;
            self.pad_bank.voice_vel_norms[slot] = vel_norm;
            self.pad_bank.voice_comp_lp[slot] = [0.0; 3];
            self.pad_bank.voice_comp_smooth[slot] = init_comp;
            return;
        }
        let evict_idx = self
            .voices
            .iter()
            .enumerate()
            .filter(|(_, (v, ..))| v.amp_env().is_fade_out)
            .min_by(|(_, (a, ..)), (_, (b, ..))| {
                a.amp_env()
                    .current_level
                    .total_cmp(&b.amp_env().current_level)
            })
            .or_else(|| {
                self.voices
                    .iter()
                    .enumerate()
                    .filter(|(_, (v, ..))| {
                        v.amp_env().state == crate::dsp::envelope::EnvelopeState::Release
                    })
                    .min_by(|(_, (a, ..)), (_, (b, ..))| {
                        a.amp_env()
                            .current_level
                            .total_cmp(&b.amp_env().current_level)
                    })
            })
            .map_or(0, |(idx, _)| idx);
        let prev_len = self.voices.len();
        self.voices.remove(evict_idx);
        self.pad_bank
            .voice_drifts
            .copy_within((evict_idx + 1)..prev_len, evict_idx);
        self.pad_bank
            .voice_vel_norms
            .copy_within((evict_idx + 1)..prev_len, evict_idx);
        self.pad_bank
            .voice_comp_lp
            .copy_within((evict_idx + 1)..prev_len, evict_idx);
        self.pad_bank
            .voice_comp_smooth
            .copy_within((evict_idx + 1)..prev_len, evict_idx);
        let slot = self.voices.len();
        self.voices.push(entry);
        self.pad_bank.voice_drifts[slot] = drift;
        self.pad_bank.voice_vel_norms[slot] = vel_norm;
        self.pad_bank.voice_comp_lp[slot] = [0.0; 3];
        self.pad_bank.voice_comp_smooth[slot] = init_comp;
    }

    fn choke_matching_voices_and_samples(&mut self, note: u8, choke_group: u8) {
        let sample_rate = self.sample_rate;
        let chokes = &self.pad_bank.pad_chokes;
        for (voice, _, voice_note, _) in &mut self.voices {
            let same_note = *voice_note == note;
            let same_choke = choke_group > 0
                && Self::pad_for_note(*voice_note)
                    .is_some_and(|voice_pad| chokes[voice_pad] as u8 == choke_group);
            if (same_note || same_choke) && !voice.is_idle() && !voice.amp_env().is_fade_out {
                voice.choke(sample_rate);
            }
        }
        for sample in &mut self.active_samples {
            let same_note = sample.note == note;
            let same_choke = choke_group > 0
                && Self::pad_for_note(sample.note)
                    .is_some_and(|sample_pad| chokes[sample_pad] as u8 == choke_group);
            if (same_note || same_choke) && !sample.fading {
                sample.begin_fade_out(sample_rate);
            }
        }
    }

    fn trigger_synth_pad_voice(
        &mut self,
        pad_idx: usize,
        note: u8,
        velocity: f32,
        delay_frames: usize,
        drift: DrumHitDriftFactors,
    ) {
        let vel_norm = VelocityMatrix::normalize_midi_velocity(velocity);
        let vel_mod = self.pad_articulations[pad_idx].evaluate_velocity(velocity);
        let user_seed_mix = if self.seed > ZERO_GAIN {
            (self.seed as u32).wrapping_mul(USER_SEED_MIX_PRIME)
        } else {
            0
        };
        let voice_seed = if self.analog_drift > ZERO_GAIN {
            let next_rng = step_xorshift32(self.pad_bank.pad_rng_states[pad_idx] ^ user_seed_mix)
                ^ drift.seed_offset;
            let non_zero_rng = if next_rng == 0 {
                BASE_PAD_RNG_SEED
            } else {
                next_rng
            };
            self.pad_bank.pad_rng_states[pad_idx] = non_zero_rng;
            non_zero_rng.wrapping_add(u32::from(note).wrapping_mul(NOTE_SEED_MIX))
        } else {
            (initial_pad_rng_states()[pad_idx] ^ user_seed_mix)
                .wrapping_add(u32::from(note).wrapping_mul(NOTE_SEED_MIX))
        };
        let model = DrumModel::from_f32(self.pad_bank.pad_models[pad_idx]);
        let mut voice = DrumVoice::new(model, self.sample_rate);
        voice.set_noise_seed(voice_seed);
        voice.trigger();
        let init_comp = self.pad_bank.pad_comps[pad_idx].clamp(ZERO_GAIN, UNITY_GAIN);
        self.push_or_evict_voice(
            (
                voice,
                delay_frames,
                note,
                vel_mod.amp_gain * drift.gain_mult,
            ),
            drift,
            vel_norm,
            init_comp,
        );
    }

    fn trigger_note(&mut self, note: u8, velocity: f32, delay_frames: usize) {
        let Some(pad_idx) = Self::pad_for_note(note) else {
            return;
        };
        let choke_group = self.pad_bank.pad_chokes[pad_idx] as u8;
        let user_seed = if self.seed > ZERO_GAIN {
            self.seed as u32
        } else {
            0
        };
        let drift = compute_drum_hit_drift_seeded(
            pad_idx as u32,
            user_seed,
            &mut self.pad_bank.pad_drift_counters[pad_idx],
            self.analog_drift,
        );
        self.choke_matching_voices_and_samples(note, choke_group);

        if !self.pad_articulations[pad_idx].layers.is_empty() {
            let triggered = self.pad_articulations[pad_idx]
                .trigger_layers(velocity, &mut self.pad_bank.pad_rng_states[pad_idx]);
            let base_slice_start = self.pad_bank.pad_slice_starts[pad_idx].clamp(0.0, 1.0);
            for t in triggered.as_slice() {
                let layer_len = self.pad_articulations[pad_idx].layers[t.layer_idx]
                    .samples
                    .len();
                let eff_start = (base_slice_start
                    + t.sample_start_offset * (1.0 - base_slice_start))
                    .clamp(0.0, 0.999);
                let start_pos = (eff_start * layer_len as f32) as usize;
                let init_comp = self.pad_bank.pad_comps[pad_idx].clamp(ZERO_GAIN, UNITY_GAIN);
                self.push_or_evict_sample(
                    ActiveDrumSample {
                        note,
                        pad_idx,
                        layer_idx: Some(t.layer_idx),
                        slice_start_pos: start_pos,
                        start_pos,
                        frac_pos: 0.0,
                        frac_pos_q32: 0,
                        synced_frac_bits: 0.0_f64.to_bits(),
                        delay_frames,
                        velocity: t.amp_gain * t.xfade_weight * drift.gain_mult,
                        lp_cutoff_hz: (t.lp_cutoff_hz * drift.tone_mult).clamp(80.0, 20000.0),
                        lp_state: 0.0,
                        decay_mult: t.decay_mult * drift.decay_mult,
                        fading: false,
                        fade_gain: 1.0,
                        fade_step: 0.0,
                        comp_smooth: init_comp,
                    },
                    drift,
                );
            }
        } else if let Some(data) = self.samples.get(&note).filter(|d| !d.is_empty()) {
            let src_ch = self.sample_channel_count(note);
            let total_frames = data.len() / src_ch;
            if total_frames == 0 {
                return;
            }
            let vel_mod = self.pad_articulations[pad_idx].evaluate_velocity(velocity);
            let base_slice_start = self.pad_bank.pad_slice_starts[pad_idx].clamp(0.0, 1.0);
            let eff_start = (base_slice_start
                + vel_mod.sample_start_offset * (1.0 - base_slice_start))
                .clamp(0.0, 0.999);
            let start_pos = (eff_start * total_frames as f32) as usize;
            let lp_cutoff_hz = (20000.0
                * crate::fast_math::semitone_ratio(vel_mod.cutoff_offset_st)
                * drift.tone_mult)
                .clamp(80.0, 20000.0);
            let init_comp = self.pad_bank.pad_comps[pad_idx].clamp(ZERO_GAIN, UNITY_GAIN);
            self.push_or_evict_sample(
                ActiveDrumSample {
                    note,
                    pad_idx,
                    layer_idx: None,
                    slice_start_pos: start_pos,
                    start_pos,
                    frac_pos: 0.0,
                    frac_pos_q32: 0,
                    synced_frac_bits: 0.0_f64.to_bits(),
                    delay_frames,
                    velocity: vel_mod.amp_gain * drift.gain_mult,
                    lp_cutoff_hz,
                    lp_state: 0.0,
                    decay_mult: vel_mod.attack_mult.clamp(0.25, 2.0) * drift.decay_mult,
                    fading: false,
                    fade_gain: 1.0,
                    fade_step: 0.0,
                    comp_smooth: init_comp,
                },
                drift,
            );
        } else {
            self.trigger_synth_pad_voice(pad_idx, note, velocity, delay_frames, drift);
        }
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        (self.voices.len() + self.active_samples.len()) as u32
    }

    #[inline]
    #[must_use]
    pub(super) fn sample_channel_count(&self, note: u8) -> core::num::NonZeroUsize {
        let ch = self
            .sample_channels
            .get(&note)
            .map_or(1usize, |c| usize::from(c.get()));
        // `ch` is either `1` or `NonZeroU8::get() >= 1`, so `NonZeroUsize::MIN` fallback is unreachable.
        core::num::NonZeroUsize::new(ch).unwrap_or(core::num::NonZeroUsize::MIN)
    }

    fn clear_loaded_sample(&mut self, note: u8) {
        if self.samples.remove(&note).is_some() {
            crate::logging::debug!("[DrumMachineNode] Cleared loaded sample for note {note}");
        }
        let _removed_ch = self.sample_channels.remove(&note);
        if let Some(pad_idx) = Self::pad_for_note(note) {
            let has_sibling_note = self
                .samples
                .keys()
                .any(|&other| Self::pad_for_note(other) == Some(pad_idx));
            if !has_sibling_note {
                self.pad_articulations[pad_idx].sample_rate = ZERO_GAIN;
            }
        }
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::LoadSample {
                note,
                data,
                channels,
                sample_rate,
                ..
            } => {
                if data.is_empty() {
                    self.clear_loaded_sample(note);
                    return;
                }
                let raw_ch = match channels {
                    Some(0) => {
                        crate::logging::error!(
                            "[DrumMachineNode] Rejecting LoadSample for note {note}: invalid channels=0"
                        );
                        self.clear_loaded_sample(note);
                        return;
                    }
                    Some(c) => c,
                    None => DEFAULT_LOAD_CHANNELS,
                };
                let ch_u8 = match u8::try_from(raw_ch) {
                    Ok(v) => v,
                    Err(err) => {
                        crate::logging::error!(
                            "[DrumMachineNode] Rejecting LoadSample for note {note}: channels={raw_ch} exceeds u8 ({err})"
                        );
                        self.clear_loaded_sample(note);
                        return;
                    }
                };
                let Some(ch_nz) = core::num::NonZeroU8::new(ch_u8) else {
                    crate::logging::error!(
                        "[DrumMachineNode] Rejecting LoadSample for note {note}: invalid channels=0"
                    );
                    self.clear_loaded_sample(note);
                    return;
                };
                if data.len() < raw_ch {
                    crate::logging::warn!(
                        "[DrumMachineNode] Rejecting LoadSample for note {note}: {} samples < {raw_ch} channels",
                        data.len()
                    );
                    self.clear_loaded_sample(note);
                    return;
                }
                let valid_sr = match sample_rate {
                    Some(sr) if sr.is_finite() && sr > ZERO_GAIN => sr,
                    Some(bad_sr) => {
                        crate::logging::warn!(
                            "[DrumMachineNode] Invalid sample_rate {bad_sr} for note {note}; matching engine rate"
                        );
                        ZERO_GAIN
                    }
                    None => ZERO_GAIN,
                };
                if let Some(pad_idx) = Self::pad_for_note(note) {
                    self.pad_articulations[pad_idx].sample_rate = valid_sr;
                }
                // Zero-copy storage: retain caller's `Arc<Vec<f32>>` directly and fold channels
                // on the fly inside `render_drum_sample_frames` (zero RT allocs, zero extra PSRAM).
                self.sample_channels.insert(note, ch_nz);
                self.samples.insert(note, data);
            }
            crate::graph::GraphMessage::MidiEvent(events) => {
                use crate::buffer_pool::Poolable;
                self.pending_midi.extend_from_slice(&events);
                crate::events::TimedMidiEvent::return_to_global(events);
            }
            crate::graph::GraphMessage::Custom(state_any) => {
                if let Some(state) = state_any.as_any().downcast_ref::<DrumMachineState>() {
                    self.apply_drum_machine_state(state);
                }
            }
            crate::graph::GraphMessage::HardStop => {
                self.voices.clear();
                self.active_samples.clear();
                self.pending_midi.clear();
            }
            crate::graph::GraphMessage::KillLowestPriorityVoice => {
                let sample_rate = self.sample_rate;
                if let Some((voice, ..)) = self
                    .voices
                    .iter_mut()
                    .find(|(v, ..)| !v.is_idle() && !v.amp_env().is_fade_out)
                {
                    voice.choke(sample_rate);
                } else if let Some(sample) = self.active_samples.iter_mut().find(|s| !s.fading) {
                    sample.begin_fade_out(sample_rate);
                }
            }
            message => {
                crate::logging::error!("[DrumMachineNode] Unexpected message: {message:?}");
            }
        }
    }

    pub const fn get_midi_output_impl(&mut self) -> Option<Vec<crate::events::TimedMidiEvent>> {
        None
    }

    #[must_use]
    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    pub fn reset_impl(&mut self) {
        self.voices.clear();
        self.active_samples.clear();
        self.pending_midi.clear();
        self.pad_bank.pad_rng_states = initial_pad_rng_states();
        self.pad_bank.pad_drift_counters = [0; DRUM_PAD_COUNT];
        self.pad_bank.voice_drifts = [DrumHitDriftFactors::UNITY; MAX_DRUM_VOICE_SLOTS];
        self.pad_bank.voice_vel_norms = [NOMINAL_VEL_NORM; MAX_DRUM_VOICE_SLOTS];
        self.pad_bank.voice_comp_lp = [[0.0; 3]; MAX_DRUM_VOICE_SLOTS];
        self.pad_bank.voice_comp_smooth = [0.0; MAX_DRUM_VOICE_SLOTS];
        self.pad_bank.sample_drifts = [DrumHitDriftFactors::UNITY; MAX_DRUM_SAMPLE_SLOTS];
        if let Some(scratch) = self.render_scratch.as_deref_mut() {
            scratch.reset_clap_diffusers();
        }
        self.smoother_initialized = false;
        for pad_art in &mut *self.pad_articulations {
            pad_art.rr_counter = [0; sample_articulation::MAX_RR_GROUPS];
            pad_art.last_rr_idx = [u8::MAX; sample_articulation::MAX_RR_GROUPS];
        }
    }

    /// Advances the internal voice PRNG and round-robin state for a skipped note during
    /// symbolic fast-forward (`seek_to_beat_warm`), ensuring identical noise and
    /// round-robin sequences after a warm seek without synthesizing audio voices.
    pub fn advance_rng_for_skipped_note(&mut self, note: u8, velocity: f32) {
        let Some(pad_idx) = Self::pad_for_note(note) else {
            return;
        };
        let user_seed = if self.seed > ZERO_GAIN {
            self.seed as u32
        } else {
            0
        };
        let drift = compute_drum_hit_drift_seeded(
            pad_idx as u32,
            user_seed,
            &mut self.pad_bank.pad_drift_counters[pad_idx],
            self.analog_drift,
        );
        if !self.pad_articulations[pad_idx].layers.is_empty() {
            let skipped_layers = self.pad_articulations[pad_idx]
                .trigger_layers(velocity, &mut self.pad_bank.pad_rng_states[pad_idx]);
            debug_assert!(
                !skipped_layers.is_empty(),
                "a pad with articulation layers must select at least one layer"
            );
        } else if !self.samples.contains_key(&note) && self.analog_drift > ZERO_GAIN {
            let user_seed_mix = user_seed.wrapping_mul(USER_SEED_MIX_PRIME);
            let next_rng = step_xorshift32(self.pad_bank.pad_rng_states[pad_idx] ^ user_seed_mix)
                ^ drift.seed_offset;
            self.pad_bank.pad_rng_states[pad_idx] = if next_rng == 0 {
                BASE_PAD_RNG_SEED
            } else {
                next_rng
            };
        }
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
                if out_events.len() < crate::dsp::sub_block_slicer::MAX_EVENTS_PER_BLOCK {
                    out_events.push(ev);
                }
            } else {
                ev.timing = ev.timing.saturating_sub(frames as u32);
                self.pending_midi[write_idx] = ev;
                write_idx += 1;
            }
        }
        self.pending_midi.truncate(write_idx);
        crate::dsp::sub_block_slicer::sort_midi_events_in_place(out_events, frames);
    }

    pub(crate) fn process_buffer_impl(
        &mut self,
        mut inputs: crate::graph::DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) -> crate::graph::DataBatch {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let saved_gain = self.gain;
        self.sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);

        if let Some(m) = inputs.take_midi(Self::INPUT_MIDI, pool) {
            self.pending_midi.extend_from_slice(m.as_vec());
            pool.return_midi_buffer(m);
        }

        let mut scratch = self
            .render_scratch
            .take()
            .unwrap_or_else(alloc_drum_render_scratch);
        scratch.pad_cv.populate_from_batch(&mut inputs, pool);
        self.partition_pending_midi(frames, &mut scratch.block_midi);

        let max_voices = if context.budget_exceeded() { 4 } else { 32 };
        let safe_master_tune = if self.master_tune.is_finite() {
            self.master_tune.clamp(ZERO_GAIN, UNITY_GAIN)
        } else {
            0.5
        };
        let master_factor = sample_articulation::exp2_exact_f32((safe_master_tune - 0.5) * 2.0);

        for slice in crate::dsp::sub_block_slicer::SubBlockSlicer::new(&scratch.block_midi, frames)
        {
            for ev in slice.events_at_start {
                if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                    && velocity > 0.0
                {
                    self.trigger_note(note, velocity, 0);
                }
            }
            if slice.start_frame >= slice.end_frame {
                continue;
            }
            let slice_ctx = DrumSliceRenderCtx {
                slice_start: slice.start_frame,
                slice_end: slice.end_frame,
                frames,
                channels: context.channels,
                max_voices,
                master_factor,
                sample_rate: self.sample_rate,
                pad_cv: &scratch.pad_cv,
            };
            self.render_synth_slice(&slice_ctx, &mut scratch.pad_bufs, pool);
            self.render_sample_slice(&slice_ctx, &mut scratch.pad_bufs, pool);
        }

        let gain_in = inputs.get(Self::INPUT_GAIN);
        let gain_param = if let Some(buf) = gain_in.and_then(crate::graph::DataValue::as_audio) {
            crate::graph::Param::from_audio_buffer(buf)
        } else if let Some(v) = gain_in
            .and_then(crate::graph::DataValue::as_control)
            .filter(|v| v.is_finite())
        {
            crate::graph::Param::constant(v)
        } else if let Some(slice) = context.param_slice(Self::PARAM_IDX_GAIN) {
            crate::graph::Param::modulated(slice, self.gain, ZERO_GAIN, MAX_PAD_GAIN)
        } else {
            crate::graph::Param::constant(self.gain)
        };

        let mut output_batch =
            crate::graph::DataBatch::with_capacity_and_pool(Self::OUTPUT_COUNT, pool);
        let mix_ctx = DrumMixRouteCtx {
            gain_param,
            pad_cv: &scratch.pad_cv,
            frames,
            channels: context.channels,
            sample_rate: self.sample_rate,
        };
        self.mix_and_route_pad_outputs(
            &mix_ctx,
            &mut scratch.pad_bufs,
            &mut scratch.clap_diffusers,
            &mut output_batch,
            pool,
        );

        if context
            .parameters
            .iter()
            .any(|&(idx, _)| idx == Self::PARAM_IDX_GAIN as usize)
        {
            self.gain = saved_gain;
        }
        for slot in &mut scratch.pad_bufs {
            if let Some(buf) = slot.take() {
                pool.return_audio_buffer(buf);
            }
        }
        scratch.pad_cv.recycle_all(pool);
        scratch.block_midi.clear();
        self.render_scratch = Some(scratch);
        inputs.return_to_pool(pool);
        output_batch
    }
}

/// Cold fallback heap allocation for [`DrumRenderScratch`], kept out-of-line so
/// [`DrumMachineNode::process_buffer_impl`] does not reserve a `~4.5 KiB` stack temporary.
#[cold]
#[inline(never)]
#[must_use]
fn alloc_drum_render_scratch() -> Box<DrumRenderScratch> {
    Box::new(DrumRenderScratch::new())
}

/// Stereo position of pad `pad_idx`: its kit position scaled by `spread`, offset by `pan`.
#[must_use]
pub fn pad_stereo_position(pad_idx: usize, pan: f32, spread: f32) -> f32 {
    let kit_position = DEFAULT_PAD_PANS.get(pad_idx).copied().unwrap_or(0.0);
    (kit_position * spread + pan).clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_hybrid_trap;
#[cfg(test)]
mod tests_load_sample;
#[cfg(test)]
mod tests_q32;
