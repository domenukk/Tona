use alloc::{boxed::Box, sync::Arc, vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    dsp::ParameterSmoother,
    fast_math::FastMathExt,
    graph::{AudioBufferPool, GraphMessage, ProcessContext},
};

mod grain;
mod midi;

pub use grain::GrainEnvelope;
use grain::{
    Grain, GrainSpawnParams, INV_Q24_F32, INV_SEMITONES_PER_OCTAVE, Q32_FRAC_TO_U24_SHIFT,
    Q32_FRAME_SHIFT, align_forward_grain_phase, f32_to_q32_i64,
};

/// `DEFAULT_MAX_GRAINS_LIMIT` constant.
#[cfg(any(all(target_arch = "arm", target_os = "none"), feature = "embedded-dsp"))]
pub const DEFAULT_MAX_GRAINS_LIMIT: usize = 16;
/// `DEFAULT_MAX_GRAINS_LIMIT` constant.
#[cfg(not(any(all(target_arch = "arm", target_os = "none"), feature = "embedded-dsp")))]
pub const DEFAULT_MAX_GRAINS_LIMIT: usize = 1024;

/// `DEFAULT_MAX_GRAINS_LIMIT_U32` constant.
pub const DEFAULT_MAX_GRAINS_LIMIT_U32: u32 = DEFAULT_MAX_GRAINS_LIMIT as u32;

/// `DEFAULT_MAX_GRAINS_LIMIT_F32` constant.
pub const DEFAULT_MAX_GRAINS_LIMIT_F32: f32 = DEFAULT_MAX_GRAINS_LIMIT as f32;

/// Right-sized pre-allocated grain pool capacity (`16` on embedded MCUs, `128` on desktop/Wasm).
#[cfg(any(all(target_arch = "arm", target_os = "none"), feature = "embedded-dsp"))]
pub const MAX_GRAINS: usize = 16;
/// Right-sized pre-allocated grain pool capacity (`16` on embedded MCUs, `128` on desktop/Wasm).
#[cfg(not(any(all(target_arch = "arm", target_os = "none"), feature = "embedded-dsp")))]
pub const MAX_GRAINS: usize = 128;

/// Minimum and maximum clamped grain duration in milliseconds.
const MIN_GRAIN_SIZE_MS: f32 = 1.0;
const MAX_GRAIN_SIZE_MS: f32 = 60_000.0;

/// Seed of the xorshift grain randomizer on construction and after reset.
const INITIAL_RAND_SEED: u32 = 1337;
/// MIDI note selected (middle C) on construction and after reset.
const DEFAULT_CURRENT_NOTE: u8 = 60;
/// Default grain position spray (`0.0..=1.0`) for overlapping cloud motion.
const DEFAULT_SPRAY: f32 = 0.15;
/// Default grain size in milliseconds.
const DEFAULT_GRAIN_SIZE_MS: f32 = 120.0;
/// Default grain spawn density in grains per second.
const DEFAULT_DENSITY: f32 = 28.0;
/// Cloud makeup gain compensating Hann window, distance falloff, and stereo pan law.
const CLOUD_OUTPUT_GAIN: f32 = 1.80;
const CLOUD_SOFT_KNEE_START: f32 = 0.75;
const CLOUD_SOFT_KNEE_SPAN: f32 = 0.23;
const INV_CLOUD_SOFT_KNEE_SPAN: f32 = 1.0 / CLOUD_SOFT_KNEE_SPAN;
/// Milliseconds per second conversion factor.
const MS_PER_SECOND: f32 = 1000.0;
/// Maximum semitone pitch transposition clamp range.
const MAX_PITCH_SEMITONES: f32 = 48.0;
/// Fraction divisor applied to `max_grains` when computing the overload emergency grain cap.
const EMERGENCY_GRAIN_DIVISOR: usize = 4;
/// Minimum grains always preserved under DSP overload so audio is never dropped to silence.
const EMERGENCY_MIN_GRAINS: usize = 1;
/// Maximum grains kept active during DSP overload load-shedding.
const EMERGENCY_MAX_GRAINS: usize = 4;
/// Minimum clamped sample rate (Hz) to prevent division by zero in pitch/grain-size math.
const MIN_SAMPLE_RATE_HZ: f32 = 1.0;
/// Default channel count when `GraphMessage::LoadSample` omits `channels`.
const DEFAULT_SAMPLE_CHANNELS: usize = 1;

/// Sample-rate-invariant smoothing time constant for granular cloud controls (2 ms).
const GRAIN_PARAM_SMOOTH_SECS: f32 = 0.002;
/// Sample-rate delta threshold (Hz) triggering smoother retuning.
const GRANULAR_SR_EPSILON_HZ: f32 = 0.5;
/// Maximum simultaneous held MIDI chord notes tracked by the polyphonic grain scheduler.
const MAX_HELD_GRAIN_NOTES: usize = 8;
/// Minimum clamped grain velocity multiplier on soft MIDI `NoteOn` events.
const MIN_GRAIN_VELOCITY: f32 = 0.05;

/// Single held MIDI note entry for polyphonic granular chord clouds (`0` heap allocations).
#[derive(Debug, Clone, Copy, Default)]
struct HeldGrainNote {
    active: bool,
    note: u8,
    channel: u8,
    velocity: f32,
    order: u32,
}

/// Per-note audio asset metadata stored alongside [`GranularNode::samples`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct GranularSampleMeta {
    /// Native sample rate of the loaded sample (`None` = match active `graph_sample_rate`).
    sample_rate: Option<f32>,
    /// Validated non-zero interleaved channel count (`>= 1`).
    channels: core::num::NonZeroU32,
}

/// Borrowed view of loaded per-note sample buffers and their metadata during `render_frames`.
struct SampleBank<'a> {
    samples: &'a alloc::collections::BTreeMap<u8, Arc<Vec<f32>>>,
    meta: &'a alloc::collections::BTreeMap<u8, GranularSampleMeta>,
}

/// Currently selected sample slice and metadata driving active grain playback.
struct ActiveSample<'a> {
    note: u8,
    data: &'a [f32],
    meta: GranularSampleMeta,
}

/// A state-of-the-art Granular Synthesizer processing node.
#[derive(Debug)]
#[audio_node]
#[node(name = "GranularSampler", doc = "docs/modules/granular.md", source)]
#[inputs(
    position(Control, Audio, min = 0.0, max = 1.0, default = 0.0, doc = "Pos"),
    spray(Control, min = 0.0, max = 1.0, default = 0.15, doc = "Spray"),
    size(
        Control,
        Audio,
        min = 1.0,
        max = 60000.0,
        default = 120.0,
        unit = "ms",
        doc = "Grain size (ms)"
    ),
    density(Control, min = 0.001, max = 20000.0, default = 28.0, doc = "Dens"),
    pitch(Control, Audio, min = -48.0, max = 48.0, default = 0.0, doc = "Pitch"),
    pitch_spray(Control, min = 0.0, max = 48.0, default = 0.0, doc = "P.Spry"),
    pan_spray(Control, min = 0.0, max = 1.0, default = 0.5, doc = "Pan"),
    gate(Control, min = 0.0, max = 1.0, default = 0.0, doc = "Gate"),
    x(Control, min = -1.0, max = 1.0, default = 0.0, doc = "X"),
    y(Control, min = -1.0, max = 1.0, default = 0.0, doc = "Y"),
    z(Control, min = -1.0, max = 1.0, default = 0.0, doc = "Z"),
    spatial_mode(Control, min = 0.0, max = 1.0, default = 0.0, doc = "Mode"),
    midi(Midi, required, doc = "MIDI"),
    envelope(Control, min = 0.0, max = 2.0, default = 0.0, doc = "Env"),
    reverse_prob(Control, min = 0.0, max = 1.0, default = 0.0, doc = "Reverse Prob")
)]
#[outputs(out(Audio, required, doc = "Out"))]
pub struct GranularNode {
    pub position: f32,
    pub gain: f32,
    pub spray: f32,
    pub size: f32,
    pub density: f32,
    pub pitch: f32,
    pub pitch_spray: f32,
    pub pan_spray: f32,
    pub gate: f32,
    pub envelope: f32,
    pub reverse_prob: f32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub spatial_mode: f32,

    pub samples: alloc::collections::BTreeMap<u8, Arc<Vec<f32>>>,
    sample_meta: alloc::collections::BTreeMap<u8, GranularSampleMeta>,
    pub current_note: u8,
    /// Sample rate of the loaded source audio asset (`asset_sr`).
    pub sample_rate: f32,
    /// Active output graph sample rate (`graph_sr`) for sample-rate ratio compensation.
    pub graph_sample_rate: f32,
    pub channels: u32,

    grains: Vec<Grain>,
    next_grain_samples: f32,

    pos_smoother: ParameterSmoother,
    size_smoother: ParameterSmoother,
    density_smoother: ParameterSmoother,
    pitch_smoother: ParameterSmoother,
    gain_smoother: ParameterSmoother,

    pub grain_envelope: GrainEnvelope,
    pub max_grains: usize,

    rand_seed: u32,
    pub pending_midi: Box<heapless::Vec<crate::events::TimedMidiEvent, 256>>,
    pub midi_gate_count: usize,
    held_notes: [HeldGrainNote; MAX_HELD_GRAIN_NOTES],
    current_channel: u8,
    chord_rr_idx: u8,
    note_order_seq: u32,
    last_midi_velocity: f32,
    /// Optional Scala (`.scl` / `.kbm`) microtuning table applied to grain pitch transposition.
    pub tuning_table: Option<Arc<crate::tuning::Tuning>>,
}

impl Default for GranularNode {
    fn default() -> Self {
        Self {
            position: 0.0,
            gain: 1.0,
            spray: DEFAULT_SPRAY,
            size: DEFAULT_GRAIN_SIZE_MS,
            density: DEFAULT_DENSITY,
            pitch: 0.0,
            pitch_spray: 0.0,
            pan_spray: 0.5,
            gate: 0.0,
            envelope: 0.0,
            reverse_prob: 0.0,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            spatial_mode: 0.0,

            samples: alloc::collections::BTreeMap::new(),
            sample_meta: alloc::collections::BTreeMap::new(),
            current_note: DEFAULT_CURRENT_NOTE,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            graph_sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            channels: 1,
            grains: vec![Grain::default(); MAX_GRAINS],
            next_grain_samples: 0.0,

            pos_smoother: ParameterSmoother::new_with_time_constant_f32(
                0.0,
                GRAIN_PARAM_SMOOTH_SECS,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            size_smoother: ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_GRAIN_SIZE_MS,
                GRAIN_PARAM_SMOOTH_SECS,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            density_smoother: ParameterSmoother::new_with_time_constant_f32(
                DEFAULT_DENSITY,
                GRAIN_PARAM_SMOOTH_SECS,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            pitch_smoother: ParameterSmoother::new_with_time_constant_f32(
                0.0,
                GRAIN_PARAM_SMOOTH_SECS,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            gain_smoother: ParameterSmoother::new_with_time_constant_f32(
                1.0,
                GRAIN_PARAM_SMOOTH_SECS,
                crate::constants::DEFAULT_SAMPLE_RATE,
            ),
            grain_envelope: GrainEnvelope::Hann,
            max_grains: 16,
            rand_seed: INITIAL_RAND_SEED,
            pending_midi: Box::new(heapless::Vec::new()),
            midi_gate_count: 0,
            held_notes: [HeldGrainNote::default(); MAX_HELD_GRAIN_NOTES],
            current_channel: 0,
            chord_rr_idx: 0,
            note_order_seq: 0,
            last_midi_velocity: 1.0,
            tuning_table: None,
        }
    }
}

struct ModParams<'a> {
    position: crate::graph::param::Param<'a>,
    size: crate::graph::param::Param<'a>,
    pitch: crate::graph::param::Param<'a>,
    frames: usize,
    out_channels: usize,
}

impl GranularNode {
    /// Pre-configures sample-rate-invariant granular smoothers and buffers on activation.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::sample_rate_f32(sample_rate);
        self.graph_sample_rate = sr;
        self.retune_smoothers(sr);
        if self.grains.len() < MAX_GRAINS {
            self.grains.resize_with(MAX_GRAINS, Grain::default);
        }
    }

    fn retune_smoothers(&mut self, sample_rate_hz: f32) {
        let sr = sample_rate_hz.max(MIN_SAMPLE_RATE_HZ);
        for smoother in [
            &mut self.pos_smoother,
            &mut self.size_smoother,
            &mut self.density_smoother,
            &mut self.pitch_smoother,
            &mut self.gain_smoother,
        ] {
            smoother.set_alpha_from_time_constant_f32(GRAIN_PARAM_SMOOTH_SECS, sr);
        }
    }

    /// Returns grains, scheduling, smoothers, randomizer and MIDI state to
    /// their freshly-constructed values while keeping parameters and samples.
    pub fn reset_impl(&mut self) {
        self.grains.fill(Grain::default());
        self.next_grain_samples = 0.0;
        for smoother in [
            &mut self.pos_smoother,
            &mut self.size_smoother,
            &mut self.density_smoother,
            &mut self.pitch_smoother,
        ] {
            smoother.set_immediate(smoother.target);
        }
        self.gain_smoother.set_immediate(self.gain);
        self.rand_seed = INITIAL_RAND_SEED;
        self.current_note = DEFAULT_CURRENT_NOTE;
        self.current_channel = 0;
        self.pending_midi.clear();
        self.midi_gate_count = 0;
        self.held_notes = [HeldGrainNote::default(); MAX_HELD_GRAIN_NOTES];
        self.chord_rr_idx = 0;
        self.note_order_seq = 0;
        self.last_midi_velocity = 1.0;
    }

    pub fn set_parameter_impl(&mut self, name: &str, value: crate::graph::DataValue) {
        if let Some(v) = value.as_control().filter(|x| x.is_finite()) {
            match name {
                "gain" | "vol" | "volume" | "level" => {
                    self.gain = v.clamp(0.0, 16.0);
                    self.gain_smoother.set_target(self.gain);
                }
                "max_grains" => {
                    self.max_grains = (v.fast_round() as usize).clamp(1, MAX_GRAINS);
                }
                _ => {}
            }
        }
    }

    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        let v = match name {
            "gain" | "vol" | "volume" | "level" => self.gain,
            "max_grains" => self.max_grains as f32,
            _ => return None,
        };
        Some(crate::graph::DataValue::Control(v))
    }

    #[must_use]
    pub fn active_voices_impl(&self) -> u32 {
        let grain_limit = self.max_grains.min(self.grains.len());
        let active_grains = self.grains[..grain_limit]
            .iter()
            .filter(|g| g.active)
            .count() as u32;
        active_grains.max(u32::from(
            self.midi_gate_count > 0 || self.gate > 0.0 || !self.pending_midi.is_empty(),
        ))
    }

    #[inline]
    #[must_use]
    const fn sample_frame_count(sample_values: usize, channels: core::num::NonZeroU32) -> usize {
        match channels.get() {
            1 => sample_values,
            2 => sample_values >> 1,
            other => {
                // `channels` is `NonZeroU32` and `1`/`2` matched above, so `other >= 3`.
                sample_values / (other as usize)
            }
        }
    }

    #[inline]
    #[must_use]
    fn resolve_sample_meta(
        meta_map: &alloc::collections::BTreeMap<u8, GranularSampleMeta>,
        note: u8,
        fallback_sr: f32,
        fallback_channels: u32,
    ) -> Option<GranularSampleMeta> {
        if let Some(&meta) = meta_map.get(&note) {
            return Some(meta);
        }
        let channels = core::num::NonZeroU32::new(fallback_channels)?;
        let sample_rate = (fallback_sr.is_finite() && fallback_sr > 0.0).then_some(fallback_sr);
        Some(GranularSampleMeta {
            sample_rate,
            channels,
        })
    }

    #[must_use]
    fn closest_sample_note_in(
        samples: &alloc::collections::BTreeMap<u8, Arc<Vec<f32>>>,
        note: u8,
    ) -> u8 {
        if samples.get(&note).is_some_and(|buf| !buf.is_empty()) {
            return note;
        }
        samples
            .iter()
            .filter_map(|(&k, buf)| (!buf.is_empty()).then_some(k))
            .min_by_key(|&k| i32::from(k).abs_diff(i32::from(note)))
            .unwrap_or(DEFAULT_CURRENT_NOTE)
    }

    #[inline]
    #[must_use]
    fn note_pitch_offset_semitones(
        tuning_table: Option<&Arc<crate::tuning::Tuning>>,
        note: u8,
        ref_note: u8,
    ) -> f32 {
        const SEMITONES_PER_OCTAVE: f32 = 12.0;
        if let Some(tuning) = tuning_table
            && let Some(ratio) = tuning.sample_playback_ratio(note, ref_note)
            && ratio.is_finite()
            && ratio > 0.0
        {
            return SEMITONES_PER_OCTAVE * crate::fast_math::log2_exact_f32(ratio);
        }
        (i32::from(note) - i32::from(ref_note)) as f32
    }

    #[cfg(test)]
    fn spawn_grain(
        &mut self,
        pos_pct: f32,
        spray_pct: f32,
        size_ms: f32,
        pitch_shift: f32,
        pan_spray: f32,
        sample_len: f32,
    ) {
        self.spawn_grain_within_limit(GrainSpawnParams {
            pos_pct,
            spray_pct,
            size_ms,
            pitch_shift,
            velocity_gain: 1.0,
            channel: 0,
            pan_spray,
            sample_len,
            asset_sr: self.sample_rate,
            grain_limit: self.max_grains,
            sample_data: &[],
            sample_channels: self.channels,
        });
    }

    fn spawn_grain_within_limit(&mut self, params: GrainSpawnParams<'_>) {
        const MAX_PHASE_LOCK_SPRAY_PCT: f32 = 0.02;
        let limit = params.grain_limit.min(self.grains.len());
        let Some(free_idx) = self.grains[..limit].iter().position(|g| !g.active) else {
            return;
        };
        self.rand_seed ^= self.rand_seed << 13;
        self.rand_seed ^= self.rand_seed >> 17;
        self.rand_seed ^= self.rand_seed << 5;
        let rnd = (self.rand_seed as f32) / (u32::MAX as f32);
        let spray_amt = (rnd * 2.0 - 1.0) * params.spray_pct;
        let final_pos_pct = (params.pos_pct + spray_amt).clamp(0.0, 1.0);

        let graph_sr = self.graph_sample_rate.max(MIN_SAMPLE_RATE_HZ);
        let asset_sr = params.asset_sr.max(MIN_SAMPLE_RATE_HZ);
        let size_samples = (params.size_ms / MS_PER_SECOND) * graph_sr;
        if size_samples < 1.0 {
            return;
        }

        self.rand_seed ^= self.rand_seed << 13;
        self.rand_seed ^= self.rand_seed >> 17;
        self.rand_seed ^= self.rand_seed << 5;
        let rnd_rev = (self.rand_seed as f32) / (u32::MAX as f32);
        let is_reverse = self.reverse_prob > 0.0 && rnd_rev < self.reverse_prob;

        let sr_ratio = asset_sr / graph_sr;
        let speed_mag =
            crate::fast_math::exp2_exact_f32(params.pitch_shift * INV_SEMITONES_PER_OCTAVE)
                * sr_ratio;
        let speed = if is_reverse { -speed_mag } else { speed_mag };
        let step_q32 = f32_to_q32_i64(speed);
        let travel_frames = size_samples * speed_mag;

        let raw_pos_frames = if is_reverse && final_pos_pct <= 1e-6 {
            (params.sample_len - 1.0).max(0.0)
        } else if !is_reverse && params.sample_len > travel_frames + 2.0 {
            final_pos_pct * (params.sample_len - travel_frames - 1.0)
        } else {
            final_pos_pct * (params.sample_len - 1.0).max(0.0)
        };
        let init_pos_frames = if !is_reverse
            && params.spray_pct <= MAX_PHASE_LOCK_SPRAY_PCT
            && !params.sample_data.is_empty()
        {
            align_forward_grain_phase(
                &self.grains[..limit],
                params.sample_data,
                params.sample_channels,
                raw_pos_frames,
                step_q32,
                travel_frames,
            )
        } else {
            raw_pos_frames
        };

        let grain = &mut self.grains[free_idx];
        grain.active = true;
        grain.pos_q32 = f32_to_q32_i64(init_pos_frames);
        grain.step_q32 = step_q32;
        grain.phase = 0.0;
        grain.phase_inc = 1.0 / size_samples;
        grain.envelope = self.grain_envelope;
        grain.channel = params.channel;

        self.rand_seed ^= self.rand_seed << 13;
        self.rand_seed ^= self.rand_seed >> 17;
        self.rand_seed ^= self.rand_seed << 5;
        let rnd_x = (self.rand_seed as f32) / (u32::MAX as f32) * 2.0 - 1.0;

        self.rand_seed ^= self.rand_seed << 13;
        self.rand_seed ^= self.rand_seed >> 17;
        self.rand_seed ^= self.rand_seed << 5;
        let rnd_y = (self.rand_seed as f32) / (u32::MAX as f32) * 2.0 - 1.0;

        self.rand_seed ^= self.rand_seed << 13;
        self.rand_seed ^= self.rand_seed >> 17;
        self.rand_seed ^= self.rand_seed << 5;
        let rnd_z = (self.rand_seed as f32) / (u32::MAX as f32) * 2.0 - 1.0;

        let gx = (self.x + rnd_x * params.pan_spray).clamp(-1.0, 1.0);
        let gy = (self.y + rnd_y * params.pan_spray).clamp(-1.0, 1.0);
        let gz = (self.z + rnd_z * params.pan_spray).clamp(-1.0, 1.0);

        let vel_g = params.velocity_gain;
        if self.spatial_mode >= 0.5 {
            let r = (gx * gx + gy * gy + gz * gz).fast_sqrt();
            let distance_gain = vel_g / (1.0 + r);
            let (dir_x, dir_y, dir_z) = if r > 1e-5 {
                (gx / r, gy / r, gz / r)
            } else {
                (1.0, 0.0, 0.0)
            };
            grain.spatial_coeffs = [
                core::f32::consts::FRAC_1_SQRT_2 * distance_gain,
                dir_x * distance_gain,
                dir_y * distance_gain,
                dir_z * distance_gain,
            ];
        } else {
            let r_ortho = (gx * gx + gz * gz).fast_sqrt();
            let distance_gain = vel_g / (1.0 + r_ortho);
            let pan_angle = (gy + 1.0) * core::f32::consts::FRAC_PI_4;
            grain.spatial_coeffs = [
                crate::fast_math::fast_cos(pan_angle) * distance_gain,
                crate::fast_math::fast_sin(pan_angle) * distance_gain,
                0.0,
                0.0,
            ];
        }
    }

    #[inline]
    fn interpolate(s0: [f32; 2], s1: [f32; 2], frac: f32) -> (f32, f32) {
        let v_l = s0[0] + frac * (s1[0] - s0[0]);
        let v_r = s0[1] + frac * (s1[1] - s0[1]);
        (v_l, v_r)
    }

    #[inline(always)]
    fn process_single_grain(
        grain: &mut Grain,
        sample_data: &[f32],
        channels: core::num::NonZeroU32,
        out: &mut [f32],
        is_spatial: bool,
    ) {
        let window = grain.window();
        let pos_q32 = grain.pos_q32;
        let ch = channels.get();
        let sample_limit = Self::sample_frame_count(sample_data.len(), channels);

        if pos_q32 >= 0 && sample_limit > 0 {
            const MIN_WRAP_SAMPLE_FRAMES: usize = 16;
            const MAX_WRAP_CYCLES: u64 = 64;
            let idx_u64 = (pos_q32 as u64) >> Q32_FRAME_SHIFT;
            let resolved_idx = if idx_u64 < (sample_limit as u64) {
                Some(idx_u64 as usize)
            } else if sample_limit >= MIN_WRAP_SAMPLE_FRAMES
                && idx_u64 < (sample_limit as u64).saturating_mul(MAX_WRAP_CYCLES)
            {
                Some((idx_u64 as usize) % sample_limit)
            } else {
                None
            };
            if let Some(idx) = resolved_idx {
                let frac = (((pos_q32 as u32) >> Q32_FRAC_TO_U24_SHIFT) as f32) * INV_Q24_F32;
                if idx < sample_limit.saturating_sub(1) {
                    if ch == 1 {
                        let pair = &sample_data[idx..idx + 2];
                        let v = (pair[0] + frac * (pair[1] - pair[0])) * window;
                        out[0] += v * grain.spatial_coeffs[0];
                        out[1] += v * grain.spatial_coeffs[1];
                        if is_spatial {
                            out[2] += v * grain.spatial_coeffs[2];
                            out[3] += v * grain.spatial_coeffs[3];
                        }
                    } else if ch == 2 {
                        let i0 = idx * 2;
                        let quad = &sample_data[i0..i0 + 4];
                        let v_l = (quad[0] + frac * (quad[2] - quad[0])) * window;
                        let v_r = (quad[1] + frac * (quad[3] - quad[1])) * window;
                        out[0] += v_l * grain.spatial_coeffs[0];
                        out[1] += v_r * grain.spatial_coeffs[1];
                        if is_spatial {
                            out[2] += v_l * grain.spatial_coeffs[2];
                            out[3] += v_r * grain.spatial_coeffs[3];
                        }
                    }
                } else if idx < sample_limit {
                    let mut s0 = [0.0; 2];
                    let mut s1 = [0.0; 2];
                    if ch == 1 {
                        s0 = [sample_data[idx]; 2];
                        if sample_limit >= MIN_WRAP_SAMPLE_FRAMES {
                            s1 = [sample_data[0]; 2];
                        }
                    } else if ch == 2 {
                        let i0 = idx * 2;
                        let pair = &sample_data[i0..i0 + 2];
                        s0 = [pair[0], pair[1]];
                        if sample_limit >= MIN_WRAP_SAMPLE_FRAMES {
                            s1 = [sample_data[0], sample_data[1]];
                        }
                    }
                    let (mut v_l, mut v_r) = Self::interpolate(s0, s1, frac);
                    v_l *= window;
                    v_r *= window;
                    out[0] += v_l * grain.spatial_coeffs[0];
                    out[1] += v_r * grain.spatial_coeffs[1];
                    if is_spatial {
                        out[2] += v_l * grain.spatial_coeffs[2];
                        out[3] += v_r * grain.spatial_coeffs[3];
                    }
                }
            }
        }

        grain.pos_q32 = grain.pos_q32.saturating_add(grain.step_q32);
        grain.phase += grain.phase_inc;

        if grain.phase >= 1.0 {
            grain.active = false;
        }
    }

    pub(crate) fn process(
        &mut self,
        mut inputs: GranularNodeInputs,
        outputs: &mut GranularNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let fallback_sr = if self.graph_sample_rate.is_finite() && self.graph_sample_rate > 0.0 {
            self.graph_sample_rate
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        let next_sr = crate::fast_math::sample_rate_f32_or(context.sample_rate, fallback_sr);
        if (next_sr - self.graph_sample_rate).abs() > GRANULAR_SR_EPSILON_HZ {
            self.retune_smoothers(next_sr);
        }
        self.graph_sample_rate = next_sr;
        if let Some(midi_buf) = inputs.midi.take() {
            self.extend_pending_midi(midi_buf.as_vec());
            pool.return_midi_buffer(midi_buf);
        }
        let env_idx = inputs.envelope.base().fast_round() as i32;
        self.grain_envelope = match env_idx {
            1 => GrainEnvelope::Triangular,
            2 => GrainEnvelope::Gaussian,
            _ => GrainEnvelope::Hann,
        };
        let out_channels = if inputs.spatial_mode.base() >= 0.5 {
            4
        } else {
            2
        };

        let grain_limit = self.max_grains.min(self.grains.len());
        let has_active_grains = self.grains[..grain_limit].iter().any(|g| g.active);
        let gate_open = inputs.gate.base() > 0.0 || self.midi_gate_count > 0;
        let has_block_midi = self
            .pending_midi
            .iter()
            .any(|e| (e.timing as usize) < frames);
        if !has_active_grains && !gate_open && !has_block_midi {
            self.gain_smoother.set_immediate(self.gain);
            let frames_u32 = frames as u32;
            for e in self.pending_midi.iter_mut() {
                e.timing -= frames_u32;
            }
            let silent_out = pool.get_audio_buffer_zeroed(frames, out_channels);
            outputs.set_out(silent_out, pool);
            return;
        }

        let saved_user_params = self.snapshot_and_apply_base_inputs(&inputs);
        let mut out = pool.get_audio_buffer(frames, out_channels);
        out.fill(0.0);

        let preview_note = self.resolve_preview_note(frames);
        let matched_note = Self::closest_sample_note_in(&self.samples, preview_note);
        let samples_map = core::mem::take(&mut self.samples);
        let meta_map = core::mem::take(&mut self.sample_meta);
        let mut rendered = false;
        if let Some(sample_data) = samples_map.get(&matched_note)
            && !sample_data.is_empty()
            && let Some(active_meta) =
                Self::resolve_sample_meta(&meta_map, matched_note, self.sample_rate, self.channels)
        {
            let sample_len =
                Self::sample_frame_count(sample_data.len(), active_meta.channels) as f32;
            if sample_len >= 2.0 {
                rendered = true;
                self.render_frames(
                    out.as_raw_mut(),
                    ActiveSample {
                        note: matched_note,
                        data: sample_data.as_slice(),
                        meta: active_meta,
                    },
                    &SampleBank {
                        samples: &samples_map,
                        meta: &meta_map,
                    },
                    context,
                    &ModParams {
                        position: inputs.position,
                        size: inputs.size,
                        pitch: inputs.pitch,
                        frames,
                        out_channels,
                    },
                );
            }
        }
        if !rendered {
            self.flush_block_midi_without_sample(frames, &samples_map);
        }
        self.samples = samples_map;
        self.sample_meta = meta_map;

        self.drain_consumed_block_midi(frames);
        self.restore_user_params(saved_user_params);
        outputs.set_out(out, pool);
    }

    const fn snapshot_and_apply_base_inputs(
        &mut self,
        inputs: &GranularNodeInputs<'_>,
    ) -> [f32; 14] {
        let saved = [
            self.position,
            self.spray,
            self.size,
            self.density,
            self.pitch,
            self.pitch_spray,
            self.pan_spray,
            self.gate,
            self.envelope,
            self.reverse_prob,
            self.x,
            self.y,
            self.z,
            self.spatial_mode,
        ];
        self.position = inputs.position.base();
        self.spray = inputs.spray.base();
        self.size = inputs.size.base();
        self.density = inputs.density.base();
        self.pitch = inputs.pitch.base();
        self.pitch_spray = inputs.pitch_spray.base();
        self.pan_spray = inputs.pan_spray.base();
        self.gate = inputs.gate.base();
        self.envelope = inputs.envelope.base();
        self.reverse_prob = inputs.reverse_prob.base().clamp(0.0, 1.0);
        self.x = inputs.x.base();
        self.y = inputs.y.base();
        self.z = inputs.z.base();
        self.spatial_mode = inputs.spatial_mode.base();
        saved
    }

    const fn restore_user_params(&mut self, saved: [f32; 14]) {
        [
            self.position,
            self.spray,
            self.size,
            self.density,
            self.pitch,
            self.pitch_spray,
            self.pan_spray,
            self.gate,
            self.envelope,
            self.reverse_prob,
            self.x,
            self.y,
            self.z,
            self.spatial_mode,
        ] = saved;
    }

    fn render_frames<'a>(
        &mut self,
        out_slice: &mut [f32],
        active: ActiveSample<'a>,
        bank: &SampleBank<'a>,
        ctx: &ProcessContext<'_>,
        mod_params: &ModParams<'_>,
    ) {
        let frames = mod_params.frames;
        let out_channels = mod_params.out_channels;
        let mut loaded_note = active.note;
        let mut sample_data = active.data;
        let mut active_meta = active.meta;
        let mut sample_len =
            Self::sample_frame_count(sample_data.len(), active_meta.channels) as f32;
        self.pending_midi.sort_unstable_by_key(|e| e.timing);
        let mut midi_cursor = 0;
        let mut ref_note = Self::closest_sample_note_in(bank.samples, self.current_note);

        self.density_smoother
            .set_target(self.density.clamp(0.001, 20000.0));
        self.gain_smoother.set_target(self.gain.clamp(0.0, 16.0));
        if mod_params.position.is_constant() {
            self.pos_smoother.set_target(self.position.clamp(0.0, 1.0));
        }
        if mod_params.size.is_constant() {
            self.size_smoother
                .set_target(self.size.clamp(MIN_GRAIN_SIZE_MS, MAX_GRAIN_SIZE_MS));
        }
        if mod_params.pitch.is_constant() {
            let note_offset = Self::note_pitch_offset_semitones(
                self.tuning_table.as_ref(),
                self.current_note,
                ref_note,
            );
            self.pitch_smoother.set_target(
                (self.pitch + note_offset).clamp(-MAX_PITCH_SEMITONES, MAX_PITCH_SEMITONES),
            );
        }

        let effective_max_grains = if ctx.budget_exceeded() {
            (self.max_grains / EMERGENCY_GRAIN_DIVISOR)
                .clamp(EMERGENCY_MIN_GRAINS, EMERGENCY_MAX_GRAINS)
        } else {
            self.max_grains
        };
        let grain_limit = effective_max_grains.min(self.grains.len());
        let mut span_start = 0usize;

        for i in 0..frames {
            if midi_cursor < self.pending_midi.len()
                && self.pending_midi[midi_cursor].timing as usize <= i
            {
                if span_start < i {
                    Self::render_grain_span(
                        &mut self.grains[..grain_limit],
                        sample_data,
                        active_meta.channels,
                        &mut out_slice[span_start * out_channels..i * out_channels],
                        out_channels,
                        i - span_start,
                    );
                    span_start = i;
                }
                while midi_cursor < self.pending_midi.len()
                    && self.pending_midi[midi_cursor].timing as usize <= i
                {
                    let event = self.pending_midi[midi_cursor].event;
                    self.handle_midi_event_internal(event, bank.samples);
                    let next_ref = Self::closest_sample_note_in(bank.samples, self.current_note);
                    ref_note = next_ref;
                    if next_ref != loaded_note
                        && let Some(next_vec) = bank.samples.get(&next_ref)
                        && !next_vec.is_empty()
                        && let Some(next_meta) = Self::resolve_sample_meta(
                            bank.meta,
                            next_ref,
                            self.sample_rate,
                            self.channels,
                        )
                    {
                        let next_len =
                            Self::sample_frame_count(next_vec.len(), next_meta.channels) as f32;
                        if next_len >= 2.0 {
                            loaded_note = next_ref;
                            sample_data = next_vec.as_slice();
                            active_meta = next_meta;
                            sample_len = next_len;
                        }
                    }
                    midi_cursor += 1;
                }
            }

            self.density_smoother.process();

            let pos = if mod_params.position.is_constant() {
                self.pos_smoother.process()
            } else {
                mod_params.position.at(i).clamp(0.0, 1.0)
            };
            let size = if mod_params.size.is_constant() {
                self.size_smoother.process()
            } else {
                mod_params
                    .size
                    .at(i)
                    .clamp(MIN_GRAIN_SIZE_MS, MAX_GRAIN_SIZE_MS)
            };
            let pitch = if mod_params.pitch.is_constant() {
                self.pitch_smoother.process()
            } else {
                let note_offset = Self::note_pitch_offset_semitones(
                    self.tuning_table.as_ref(),
                    self.current_note,
                    ref_note,
                );
                (mod_params.pitch.at(i) + note_offset)
                    .clamp(-MAX_PITCH_SEMITONES, MAX_PITCH_SEMITONES)
            };

            if self.gate > 0.0 || self.midi_gate_count > 0 {
                self.next_grain_samples -= 1.0;
                if self.next_grain_samples <= 0.0 {
                    if span_start < i {
                        Self::render_grain_span(
                            &mut self.grains[..grain_limit],
                            sample_data,
                            active_meta.channels,
                            &mut out_slice[span_start * out_channels..i * out_channels],
                            out_channels,
                            i - span_start,
                        );
                        span_start = i;
                    }
                    let asset_sr = active_meta.sample_rate.unwrap_or(self.graph_sample_rate);
                    self.spawn_due_grain(
                        (pos, size, pitch, ref_note),
                        (sample_len, asset_sr, grain_limit),
                        (sample_data, active_meta.channels.get()),
                    );
                }
            }
        }

        if span_start < frames {
            Self::render_grain_span(
                &mut self.grains[..grain_limit],
                sample_data,
                active_meta.channels,
                &mut out_slice[span_start * out_channels..frames * out_channels],
                out_channels,
                frames - span_start,
            );
        }
        self.apply_cloud_gain_and_clamp(
            &mut out_slice[..frames * out_channels],
            frames,
            out_channels,
        );
    }

    #[inline]
    fn soft_knee_cloud_sample(x: f32) -> f32 {
        let abs_x = x.abs();
        if abs_x <= CLOUD_SOFT_KNEE_START {
            x
        } else {
            let excess = (abs_x - CLOUD_SOFT_KNEE_START) * INV_CLOUD_SOFT_KNEE_SPAN;
            (CLOUD_SOFT_KNEE_START + CLOUD_SOFT_KNEE_SPAN * crate::fast_math::fast_tanh(excess))
                .copysign(x)
        }
    }

    fn apply_cloud_gain_and_clamp(
        &mut self,
        out_slice: &mut [f32],
        frames: usize,
        out_channels: usize,
    ) {
        if self.gain_smoother.is_settled() {
            let out_gain = CLOUD_OUTPUT_GAIN * self.gain_smoother.current;
            for s in out_slice {
                *s = Self::soft_knee_cloud_sample(*s * out_gain);
            }
        } else {
            for frame in out_slice.chunks_exact_mut(out_channels.max(1)).take(frames) {
                let out_gain = CLOUD_OUTPUT_GAIN * self.gain_smoother.process();
                for s in frame {
                    *s = Self::soft_knee_cloud_sample(*s * out_gain);
                }
            }
        }
    }

    /// Accumulates all active grains across a contiguous spawn-free span `0..span_frames` in
    /// **grain-major** order (`for grain { for f in 0..span_frames }`), turning `16 * N`
    /// interleaved random QMI PSRAM jumps into `<= 16` sequential PSRAM cache bursts while
    /// preserving bit-exact summation order with frame-major rendering.
    #[inline(never)]
    fn render_grain_span(
        grains: &mut [Grain],
        sample_data: &[f32],
        channels: core::num::NonZeroU32,
        out_span: &mut [f32],
        out_channels: usize,
        span_frames: usize,
    ) {
        let is_spatial = out_channels >= 4;
        for grain in grains {
            if !grain.active {
                continue;
            }
            for f in 0..span_frames {
                let base = f * out_channels;
                Self::process_single_grain(
                    grain,
                    sample_data,
                    channels,
                    &mut out_span[base..base + out_channels],
                    is_spatial,
                );
                if !grain.active {
                    break;
                }
            }
        }
    }

    /// Spawns a due grain when `next_grain_samples <= 0.0` and schedules the next inter-onset delay.
    fn spawn_due_grain(
        &mut self,
        (pos, size, pitch, ref_note): (f32, f32, f32, u8),
        (sample_len, asset_sr, grain_limit): (f32, f32, usize),
        (sample_data, sample_channels): (&[f32], u32),
    ) {
        let (base_pitch, velocity_gain, channel) =
            self.next_poly_grain_pitch_and_vel(pitch, ref_note);
        self.rand_seed ^= self.rand_seed << 13;
        self.rand_seed ^= self.rand_seed >> 17;
        self.rand_seed ^= self.rand_seed << 5;
        let rnd = (self.rand_seed as f32) / (u32::MAX as f32);
        let pitch_shift = base_pitch + (rnd * 2.0 - 1.0) * self.pitch_spray;

        self.spawn_grain_within_limit(GrainSpawnParams {
            pos_pct: pos,
            spray_pct: self.spray,
            size_ms: size,
            pitch_shift,
            velocity_gain,
            channel,
            pan_spray: self.pan_spray,
            sample_len,
            asset_sr,
            grain_limit,
            sample_data,
            sample_channels,
        });
        let density_samples = self.graph_sample_rate / self.density_smoother.current;
        self.next_grain_samples += density_samples;
    }

    pub fn handle_midi_event_impl(&mut self, event: crate::events::TimedMidiEvent) {
        if let Err(err) = self.pending_midi.push(event) {
            crate::logging::warn!("Granular: pending_midi full, dropping event: {err:?}");
        }
    }

    pub fn handle_message_impl(&mut self, message: GraphMessage) {
        use crate::buffer_pool::Poolable;
        match message {
            GraphMessage::HardStop => {
                for grain in &mut self.grains {
                    grain.active = false;
                }
                self.midi_gate_count = 0;
                self.current_channel = 0;
                self.held_notes = [HeldGrainNote::default(); MAX_HELD_GRAIN_NOTES];
                self.pending_midi.clear();
            }
            GraphMessage::KillLowestPriorityVoice => {
                if let Some(grain) = self.grains.iter_mut().find(|g| g.active) {
                    grain.active = false;
                }
            }
            GraphMessage::MidiEvent(events) => {
                self.extend_pending_midi(&events);
                crate::events::TimedMidiEvent::return_to_global(events);
            }
            GraphMessage::TriggerNote { note, velocity } => {
                self.handle_midi_event_impl(crate::events::TimedMidiEvent {
                    timing: 0,
                    event: crate::events::MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity,
                    },
                });
            }
            GraphMessage::ReleaseNote { note } => {
                self.handle_midi_event_impl(crate::events::TimedMidiEvent {
                    timing: 0,
                    event: crate::events::MidiEvent::NoteOff {
                        channel: 0,
                        note,
                        velocity: 0.0,
                    },
                });
            }
            GraphMessage::LoadSample {
                data,
                sample_rate,
                channels,
                note,
                ..
            } => {
                if data.is_empty() {
                    self.samples.remove(&note);
                    self.sample_meta.remove(&note);
                    return;
                }
                let raw_channels = match channels {
                    Some(0) => {
                        crate::logging::error!(
                            "[GranularNode] Rejecting LoadSample for note {note}: invalid channels=0"
                        );
                        self.samples.remove(&note);
                        self.sample_meta.remove(&note);
                        return;
                    }
                    Some(ch) => ch,
                    None => DEFAULT_SAMPLE_CHANNELS,
                };
                let ch_u32 = match u32::try_from(raw_channels) {
                    Ok(v) => v,
                    Err(err) => {
                        crate::logging::error!(
                            "[GranularNode] Rejecting LoadSample for note {note}: channel count {raw_channels} exceeds u32 ({err})"
                        );
                        self.samples.remove(&note);
                        self.sample_meta.remove(&note);
                        return;
                    }
                };
                let Some(valid_channels) = core::num::NonZeroU32::new(ch_u32) else {
                    return;
                };
                let valid_sr = match sample_rate {
                    Some(sr) if sr.is_finite() && sr > 0.0 => Some(sr),
                    Some(bad_sr) => {
                        crate::logging::warn!(
                            "[GranularNode] Invalid sample_rate {bad_sr} for note {note}; matching engine rate"
                        );
                        None
                    }
                    None => None,
                };
                self.samples.insert(note, data);
                self.sample_meta.insert(
                    note,
                    GranularSampleMeta {
                        sample_rate: valid_sr,
                        channels: valid_channels,
                    },
                );
                self.sample_rate = valid_sr.unwrap_or(self.graph_sample_rate);
                self.channels = valid_channels.get();
            }
            GraphMessage::LoadScl { data } => {
                crate::modules::tuning_helpers::apply_load_scl(&mut self.tuning_table, &data);
            }
            GraphMessage::LoadKbm { data } => {
                crate::modules::tuning_helpers::apply_load_kbm(&mut self.tuning_table, &data);
            }
            message => {
                crate::logging::error!("[GranularNode] Unexpected message: {message:?}");
            }
        }
    }
}

#[cfg(test)]
mod tests;
