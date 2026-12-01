use alloc::{boxed::Box, vec, vec::Vec};

use crate::{
    events::MidiEvent,
    graph::{AudioBufferExt, AudioBufferPool, ProcessContext, parameter::GraphParameterSmoother},
};

mod midi;
mod poly;
pub use poly::WaveguideChannel;
use poly::{
    MAX_POLY_WAVEGUIDE_VOICES, PolyWaveguideSmoothers, WaveguidePolyVoice, compute_body_cache,
    compute_dispersion_cache, compute_smooth_pluck_pair, process_string_core,
    release_feedback_multiplier, velocity_exciter_lp_coeffs,
};

/// `WaveguideNode` struct — 8-voice polyphonic physical-modeling plucked string & resonator.
#[derive(Debug)]
#[audio_engine_macros::audio_node]
#[node(name = "Waveguide", doc = "docs/modules/waveguide.md", source)]
#[inputs(
    r#in(Audio, doc = "Excitation Input"),
    midi(Midi, doc = "MIDI"),
    freq(Control, Audio, default = 440.0, min = 20.0, max = 10000.0, unit = "Hz", doc = "Fundamental Frequency"),
    damping(Control, default = 0.5, min = 0.0, max = 1.0, doc = "HF Damping"),
    feedback(Control, default = 0.99, min = 0.0, max = 1.0, doc = "Feedback (Decay)"),
    stiffness(Control, default = 0.0, min = -0.99, max = 0.99, doc = "Stiffness (Inharmonicity)"),
    pick_pos(Control, default = 0.2, min = 0.01, max = 0.5, doc = "Pick Position"),
    tension(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Tension Modulation"),
    mix(Control, default = 1.0, min = 0.0, max = 1.0, doc = "Dry/Wet Mix"),
    exciter(Control, default = 0.5, min = 0.0, max = 1.0, doc = "Exciter Gain"),
    body_size(Control, default = 0.5, min = 0.0, max = 1.0, doc = "Body Size Multiplier"),
    tone(Control, default = 0.5, min = 0.0, max = 1.0, doc = "Tone (HF Content)")
)]
#[outputs(out(Audio, required, doc = "Mono/Stereo Output"))]
pub struct WaveguideNode {
    pub gain: f32,
    pub freq: f32,
    /// Semitone offset applied to the fundamental frequency (`-24.0..=24.0`).
    pub pitch_offset: f32,
    pub damping: f32,
    pub feedback: f32,
    pub stiffness: f32,
    pub pick_pos: f32,
    pub tension: f32,
    pub mix: f32,
    /// Exciter gain (0.0–1.0): controls the intensity of the internal excitation burst.
    pub exciter: f32,
    /// Body size multiplier (0.0–1.0): scales the soundboard cavity resonance frequencies.
    pub body_size: f32,
    /// Tone control (0.0–1.0): adjusts high-frequency content of the output.
    pub tone: f32,
    channels: Vec<WaveguideChannel>,
    poly_voices: Vec<WaveguidePolyVoice>,
    pub pending_midi: Box<heapless::Vec<crate::events::TimedMidiEvent, 256>>,
    pub excitation_samples: usize,
    pub excitation_total: usize,
    pub onset_delay: usize,
    pub last_velocity: f32,
    pub midi_freq_override: bool,
    primary_note: Option<(u8, u8)>,
    primary_released: bool,
    primary_steal_rem: usize,
    voice_age_counter: u64,
    param_freq: f32,
    last_input_freq: f32,
    runtime_freq_dirty: bool,
    last_sample_rate: f32,
    smoothed_poly_scale: f32,
    rand_seed: u32,
    pub freq_smoother: GraphParameterSmoother,
    pub damping_smoother: GraphParameterSmoother,
    pub feedback_smoother: GraphParameterSmoother,
    pub stiffness_smoother: GraphParameterSmoother,
    pub pick_pos_smoother: GraphParameterSmoother,
    pub tension_smoother: GraphParameterSmoother,
    pub mix_smoother: GraphParameterSmoother,
    pub gain_smoother: GraphParameterSmoother,
    body_cache: WaveguideBodyCache,
    dispersion_cache: WaveguideDispersionCache,
    coeff_recomputes: u64,
    ring_hold_samples: usize,
    /// Optional Scala (`.scl` / `.kbm`) microtuning table applied to MIDI `NoteOn` pitch resolution.
    pub tuning_table: Option<alloc::sync::Arc<crate::tuning::Tuning>>,
    block_midi_scratch: Vec<crate::events::TimedMidiEvent>,
}

const DEFAULT_WAVEGUIDE_RAND_SEED: u32 = 12345;
#[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
const MAX_PREALLOCATED_CHANNELS: usize = 2;
#[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
const MAX_PREALLOCATED_CHANNELS: usize = 16;
#[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
pub(super) const DELAY_BUFFER_LEN: usize = 2400;
#[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
pub(super) const DELAY_BUFFER_LEN: usize = 16384;
pub(super) const RING_ENERGY_SILENCE_EPSILON: f32 = 1.0e-6;
const INPUT_SILENCE_EPSILON: f32 = 1.0e-7;
const REFERENCE_SAMPLE_RATE: f32 = 44_100.0;
pub(super) const MAX_PLUCK_DURATION_S: f32 = 512.0 / REFERENCE_SAMPLE_RATE;
pub(super) const MIN_PLUCK_FREQ_HZ: f32 = 60.0;
pub(super) const MAX_PLUCK_FREQ_HZ: f32 = 2000.0;
pub(super) const MIN_WAVEGUIDE_F0_HZ: f32 = 20.0;
const MAX_NYQUIST_F0_RATIO: f32 = 0.45;
pub(super) const EXCITER_MID_WEIGHT: f32 = 0.92;
pub(super) const EXCITER_SIDE_WEIGHT: f32 = 0.42;
pub(super) const EXCITER_LP_CUTOFF_HZ: f32 = 2_600.0;
pub(super) const EXCITER_LP_REF_VAR_RATIO: f32 = 0.20 / 1.80;
pub(super) const EXCITER_WARMTH_MAKEUP: f32 = 0.46;
pub(super) const PICK_TRANSIENT_BLEND: f32 = 0.018;
const EXCITER_DC_CUTOFF_HZ: f32 = 70.5;
pub(super) const TENSION_LOOP_DC_LEAK: f32 = 0.0002;
const OUTPUT_DC_CUTOFF_HZ: f32 = 35.2;
const WAVEGUIDE_OUTPUT_GAIN: f32 = 1.58;
/// Soft-saturation output ceiling for physical waveguide voices (leaves headroom for post-saturation DC blocker).
pub const WAVEGUIDE_SATURATION_CEILING: f32 = 0.60;
const WAVEGUIDE_INV_SATURATION_CEILING: f32 = 1.0 / WAVEGUIDE_SATURATION_CEILING;
const BRIDGE_STEREO_SIDE_HALF: f32 = 0.24;
const POLY_HEADROOM_AUDIBLE_PEAK: f32 = 0.02;
pub(super) const BODY_BASE_CUTOFF_HZ: f32 = 280.0;
const BODY_MIN_CUTOFF_HZ: f32 = 95.0;
pub(super) const BODY_CUTOFF_RATIO: f32 = BODY_MIN_CUTOFF_HZ / BODY_BASE_CUTOFF_HZ;
pub(super) const BODY_DAMPING_K: f32 = 1.0 / 2.2;
pub(super) const BODY_MIX_BASE: f32 = 0.20;
pub(super) const BODY_MIX_SPAN: f32 = 0.65;
const UNSET_CACHE_BITS: u32 = u32::MAX;
pub(super) const LCG_MULTIPLIER: u32 = 1_103_515_245;
pub(super) const LCG_INCREMENT: u32 = 12_345;
pub(super) const STEAL_LOOP_DAMP_MULT: f32 = 0.80;
pub(super) const MIN_STRIKE_VEL: f32 = 0.05;
const POLY_HEADROOM_EXP: f32 = 0.42;

#[derive(Debug, Clone, Copy)]
pub(super) struct WaveguideBodyCache {
    pub body_size_bits: u32,
    pub sample_rate_bits: u32,
    pub a1: f32,
    pub a2: f32,
    pub a3: f32,
    pub wa1: f32,
    pub wa2: f32,
    pub wa3: f32,
    pub mix: f32,
}

impl Default for WaveguideBodyCache {
    fn default() -> Self {
        Self {
            body_size_bits: UNSET_CACHE_BITS,
            sample_rate_bits: UNSET_CACHE_BITS,
            a1: 0.0,
            a2: 0.0,
            a3: 0.0,
            wa1: 0.0,
            wa2: 0.0,
            wa3: 0.0,
            mix: BODY_MIX_BASE,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct WaveguideDispersionCache {
    pub f0_bits: u32,
    pub damping_bits: u32,
    pub stiffness_bits: u32,
    pub sample_rate_bits: u32,
    pub period_samples: f32,
    pub phase_delay_samples: f32,
    pub g: f32,
    pub lp_pole: f32,
}

impl Default for WaveguideDispersionCache {
    fn default() -> Self {
        Self {
            f0_bits: UNSET_CACHE_BITS,
            damping_bits: UNSET_CACHE_BITS,
            stiffness_bits: UNSET_CACHE_BITS,
            sample_rate_bits: UNSET_CACHE_BITS,
            period_samples: 100.0,
            phase_delay_samples: 0.0,
            g: 0.0,
            lp_pole: 0.25,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct SampleLoopParams {
    pub period_samples: f32,
    pub phase_delay_samples: f32,
    pub g: f32,
    pub lp_pole: f32,
    pub feedback: f32,
    pub pick_pos: f32,
    pub tension: f32,
    pub mix: f32,
    pub dry_sample: f32,
    pub tone_coeff: f32,
    pub excite_active: bool,
    pub excite_sample: f32,
    pub exciter_lp_alpha: f32,
    pub exciter_dc_pole: f32,
    pub tension_dc_leak: f32,
    pub body: WaveguideBodyCache,
}

impl Default for WaveguideNode {
    fn default() -> Self {
        Self {
            gain: 1.0,
            freq: crate::constants::DEFAULT_REFERENCE_FREQUENCY,
            pitch_offset: 0.0,
            damping: 0.5,
            feedback: 0.99,
            stiffness: 0.0,
            pick_pos: 0.2,
            tension: 0.0,
            mix: 1.0,
            exciter: 0.5,
            body_size: 0.5,
            tone: 0.5,
            channels: vec![WaveguideChannel::default(); 2],
            poly_voices: poly::alloc_poly_voices(),
            pending_midi: Box::new(heapless::Vec::new()),
            excitation_samples: 0,
            excitation_total: 0,
            onset_delay: 0,
            last_velocity: 1.0,
            midi_freq_override: false,
            primary_note: None,
            primary_released: false,
            primary_steal_rem: 0,
            voice_age_counter: 0,
            param_freq: crate::constants::DEFAULT_REFERENCE_FREQUENCY,
            last_input_freq: f32::NAN,
            runtime_freq_dirty: false,
            last_sample_rate: 0.0,
            smoothed_poly_scale: 1.0,
            rand_seed: DEFAULT_WAVEGUIDE_RAND_SEED,
            freq_smoother: GraphParameterSmoother::new(
                crate::constants::DEFAULT_REFERENCE_FREQUENCY,
            ),
            damping_smoother: GraphParameterSmoother::new(0.5),
            feedback_smoother: GraphParameterSmoother::new(0.99),
            stiffness_smoother: GraphParameterSmoother::new(0.0),
            pick_pos_smoother: GraphParameterSmoother::new(0.2),
            tension_smoother: GraphParameterSmoother::new(0.0),
            mix_smoother: GraphParameterSmoother::new(1.0),
            gain_smoother: GraphParameterSmoother::new(1.0),
            body_cache: WaveguideBodyCache::default(),
            dispersion_cache: WaveguideDispersionCache::default(),
            coeff_recomputes: 0,
            ring_hold_samples: 0,
            tuning_table: None,
            block_midi_scratch: Vec::with_capacity(
                crate::dsp::sub_block_slicer::MAX_EVENTS_PER_BLOCK,
            ),
        }
    }
}

impl WaveguideNode {
    /// Number of times body-cavity or string-dispersion trig/division coefficients were recomputed.
    #[must_use]
    pub const fn coeff_recompute_count(&self) -> u64 {
        self.coeff_recomputes
    }

    /// Reset internal delay lines, filter states, excitation counters, caches, and smoothers.
    pub fn reset_impl(&mut self) {
        self.pending_midi.clear();
        self.block_midi_scratch.clear();
        if self.runtime_freq_dirty {
            self.freq = self.param_freq;
            self.runtime_freq_dirty = false;
        }
        self.excitation_samples = 0;
        self.excitation_total = 0;
        self.onset_delay = 0;
        self.last_velocity = 1.0;
        self.midi_freq_override = false;
        self.primary_note = None;
        self.primary_released = false;
        self.primary_steal_rem = 0;
        self.voice_age_counter = 0;
        self.last_input_freq = f32::NAN;
        self.smoothed_poly_scale = 1.0;
        self.rand_seed = DEFAULT_WAVEGUIDE_RAND_SEED;
        self.body_cache = WaveguideBodyCache::default();
        self.dispersion_cache = WaveguideDispersionCache::default();
        self.coeff_recomputes = 0;
        self.ring_hold_samples = 0;
        for channel in &mut self.channels {
            channel.clear_state();
        }
        for (idx, pv) in self.poly_voices.iter_mut().enumerate() {
            pv.clear(idx as u32);
        }
        self.freq_smoother.reset(self.freq);
        self.damping_smoother.reset(self.damping);
        self.feedback_smoother.reset(self.feedback);
        self.stiffness_smoother.reset(self.stiffness);
        self.pick_pos_smoother.reset(self.pick_pos);
        self.tension_smoother.reset(self.tension);
        self.mix_smoother.reset(self.mix);
        self.gain_smoother.reset(self.gain);
    }

    /// Pre-allocate per-channel and polyphonic voice state before real-time `process()`.
    pub fn activate_impl(&mut self, _sample_rate: f64, _max_frames: usize) {
        if self.channels.len() < MAX_PREALLOCATED_CHANNELS {
            self.channels
                .resize_with(MAX_PREALLOCATED_CHANNELS, WaveguideChannel::default);
        }
        if self.poly_voices.len() < MAX_POLY_WAVEGUIDE_VOICES {
            let cur = self.poly_voices.len();
            self.poly_voices
                .reserve_exact(MAX_POLY_WAVEGUIDE_VOICES - cur);
            for idx in cur..MAX_POLY_WAVEGUIDE_VOICES {
                self.poly_voices.push(WaveguidePolyVoice::new(idx as u32));
            }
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
            "freq" | "frequency" => {
                self.freq = v.clamp(20.0, 20_000.0);
                self.param_freq = self.freq;
                self.last_input_freq = self.freq;
                self.runtime_freq_dirty = false;
                self.midi_freq_override = false;
            }
            "gain" | "vol" | "volume" | "level" => self.gain = v.clamp(0.0, 16.0),
            "pitch" | "pitch_offset" => self.pitch_offset = v.clamp(-24.0, 24.0),
            "exciter" => self.exciter = v.clamp(0.0, 1.0),
            "body_size" => self.body_size = v.clamp(0.0, 1.0),
            "material" | "stiffness" => self.stiffness = v.clamp(-0.99, 0.99),
            "position" | "pick_pos" => self.pick_pos = v.clamp(0.01, 0.5),
            "fdbk" | "feedback" | "decay" => self.feedback = v.clamp(0.0, 1.0),
            "tone" | "brightness" => self.tone = v.clamp(0.0, 1.0),
            "damp" | "damping" => self.damping = v.clamp(0.0, 1.0),
            "tension" => self.tension = v.clamp(0.0, 1.0),
            "mix" => self.mix = v.clamp(0.0, 1.0),
            _ => {}
        }
    }

    /// Retrieve UI parameter aliases.
    #[must_use]
    pub fn get_parameter_impl(&self, name: &str) -> Option<crate::graph::DataValue> {
        match name {
            "gain" | "vol" | "volume" | "level" => {
                Some(crate::graph::DataValue::Control(self.gain))
            }
            "pitch" | "pitch_offset" => Some(crate::graph::DataValue::Control(self.pitch_offset)),
            "exciter" => Some(crate::graph::DataValue::Control(self.exciter)),
            "body_size" => Some(crate::graph::DataValue::Control(self.body_size)),
            "material" => Some(crate::graph::DataValue::Control(self.stiffness)),
            "position" => Some(crate::graph::DataValue::Control(self.pick_pos)),
            "fdbk" | "decay" => Some(crate::graph::DataValue::Control(self.feedback)),
            "tone" | "brightness" => Some(crate::graph::DataValue::Control(self.tone)),
            "damp" => Some(crate::graph::DataValue::Control(self.damping)),
            _ => None,
        }
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    #[must_use]
    pub fn active_voices_impl(&self) -> u32 {
        let primary = u32::from(
            self.excitation_samples > 0
                || self.ring_hold_samples > 0
                || (!self.pending_midi.is_empty() && self.poly_voices.iter().all(|v| !v.active)),
        );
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

    #[inline]
    fn resolve_body_coeffs(&mut self, sample_rate: f32) -> WaveguideBodyCache {
        let body_amt = self.body_size.clamp(0.0, 1.0);
        let body_bits = body_amt.to_bits();
        let sr_bits = sample_rate.to_bits();
        if self.body_cache.body_size_bits != body_bits
            || self.body_cache.sample_rate_bits != sr_bits
        {
            self.body_cache = compute_body_cache(body_amt, sample_rate, body_bits, sr_bits);
            self.coeff_recomputes = self.coeff_recomputes.saturating_add(1);
        }
        self.body_cache
    }

    #[inline]
    fn resolve_dispersion_coeffs(
        &mut self,
        target_f0: f32,
        damping: f32,
        stiffness: f32,
        sample_rate: f32,
    ) -> WaveguideDispersionCache {
        let f0_bits = target_f0.to_bits();
        let damp_bits = damping.to_bits();
        let stiff_bits = stiffness.to_bits();
        let sr_bits = sample_rate.to_bits();
        if self.dispersion_cache.f0_bits != f0_bits
            || self.dispersion_cache.damping_bits != damp_bits
            || self.dispersion_cache.stiffness_bits != stiff_bits
            || self.dispersion_cache.sample_rate_bits != sr_bits
        {
            self.dispersion_cache =
                compute_dispersion_cache(target_f0, damping, stiffness, sample_rate);
            self.coeff_recomputes = self.coeff_recomputes.saturating_add(1);
        }
        self.dispersion_cache
    }

    #[inline]
    fn sample_excite_pair(&mut self, excite_active: bool, lp_var_comp: f32) -> [f32; 2] {
        compute_smooth_pluck_pair(
            &mut self.rand_seed,
            excite_active,
            (self.excitation_samples, self.excitation_total),
            (
                self.exciter,
                self.last_velocity,
                lp_var_comp,
                EXCITER_WARMTH_MAKEUP,
            ),
        )
    }

    #[inline]
    fn soft_saturate_ceiling(x: f32, inv_ceiling: f32) -> f32 {
        let u = x * inv_ceiling;
        let u2 = u * u;
        x / libm::sqrtf(libm::sqrtf(1.0 + u2 * u2))
    }

    fn finalize_output_block(
        &mut self,
        raw_out: &mut [f32],
        frames: usize,
        chan_count: usize,
        (output_dc_pole, inv_sr, target_poly_scale): (f32, f32, f32),
    ) {
        const POLY_ATTACK_TAU_S: f32 = 0.0002;
        const POLY_RELEASE_TAU_S: f32 = 0.010;
        let alpha_down = 1.0 - libm::expf(-inv_sr / POLY_ATTACK_TAU_S);
        let alpha_up = 1.0 - libm::expf(-inv_sr / POLY_RELEASE_TAU_S);
        for i in 0..frames {
            let gain = self.gain_smoother.next_value();
            let alpha = if target_poly_scale < self.smoothed_poly_scale {
                alpha_down
            } else {
                alpha_up
            };
            self.smoothed_poly_scale += alpha * (target_poly_scale - self.smoothed_poly_scale);
            let out_scale = WAVEGUIDE_OUTPUT_GAIN * self.smoothed_poly_scale;
            if chan_count == 2 {
                let base = i * 2;
                let (wl, wr) = poly::apply_soundboard_stereo_frame(
                    &mut self.channels[..2],
                    raw_out[base] * out_scale,
                    raw_out[base + 1] * out_scale,
                    inv_sr,
                );
                raw_out[base] = wl;
                raw_out[base + 1] = wr;
            }
            for (ch, channel) in self.channels.iter_mut().enumerate().take(chan_count) {
                let idx = i * chan_count + ch;
                let scaled = if chan_count == 2 {
                    raw_out[idx]
                } else {
                    raw_out[idx] * out_scale
                };
                let pre_dc = Self::soft_saturate_ceiling(scaled, WAVEGUIDE_INV_SATURATION_CEILING);
                raw_out[idx] = channel.apply_output_dc_block(pre_dc, output_dc_pole) * gain;
            }
        }
    }

    pub(crate) fn process(
        &mut self,
        mut inputs: WaveguideNodeInputs,
        outputs: &mut WaveguideNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = crate::dsp::ScopedFlushDenormal::new();
        let chan_count = context.channels;
        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);
        let inv_sr = 1.0 / sample_rate;
        if self.channels.len() < chan_count {
            self.channels
                .resize_with(chan_count, WaveguideChannel::default);
        }

        let mut audio_in = inputs
            .r#in
            .take()
            .unwrap_or_zeroed(frames, chan_count, pool);
        if audio_in.frames() != frames || audio_in.channels() != chan_count {
            audio_in.resize(frames, chan_count, 0.0);
        }

        if let Some(midi_buf) = inputs.midi.take() {
            for &ev in midi_buf.as_vec() {
                self.handle_midi_event_impl(ev);
            }
            pool.return_midi_buffer(midi_buf);
        }
        let mut block_midi = core::mem::take(&mut self.block_midi_scratch);
        self.partition_pending_midi(frames, &mut block_midi);
        let has_note_on_at_zero = block_midi.iter().any(|ev| {
            ev.timing == 0
                && matches!(
                    ev.event,
                    MidiEvent::NoteOn { velocity, .. } if velocity.is_finite() && velocity > 0.0
                )
        });
        self.sync_non_midi_inputs(&inputs, sample_rate, has_note_on_at_zero);

        let input_silent = audio_in.is_silent()
            || audio_in
                .as_raw()
                .iter()
                .all(|&s| !s.is_finite() || s.abs() <= INPUT_SILENCE_EPSILON);
        let any_poly_init = self.poly_voices.iter().any(|v| v.active);
        if !input_silent {
            self.ring_hold_samples = self.ring_hold_samples.max(DELAY_BUFFER_LEN);
        } else if self.excitation_samples == 0
            && self.ring_hold_samples == 0
            && !any_poly_init
            && block_midi.is_empty()
        {
            self.advance_smoothers_idle(frames);
            self.block_midi_scratch = block_midi;
            if !audio_in.is_silent() {
                pool.return_audio_buffer(audio_in);
                audio_in = pool.get_audio_buffer_zeroed(frames, chan_count);
            }
            outputs.set_out(audio_in, pool);
            return;
        }

        let body = self.resolve_body_coeffs(sample_rate);
        let base_tone = self.tone.clamp(0.05, 1.0);
        let tone_coeff = if base_tone >= 0.9999 {
            1.0
        } else {
            (1.0 - libm::powf(1.0 - base_tone, REFERENCE_SAMPLE_RATE * inv_sr)).clamp(0.01, 1.0)
        };
        let exciter_dc_pole = libm::expf(-core::f32::consts::TAU * EXCITER_DC_CUTOFF_HZ * inv_sr);
        let output_dc_pole = libm::expf(-core::f32::consts::TAU * OUTPUT_DC_CUTOFF_HZ * inv_sr);
        let tension_dc_leak =
            (TENSION_LOOP_DC_LEAK * REFERENCE_SAMPLE_RATE * inv_sr).clamp(1.0e-6, 0.05);
        let pitch_ratio = if self.pitch_offset.is_finite() && self.pitch_offset.abs() > 1e-5 {
            crate::fast_math::semitone_ratio(self.pitch_offset)
        } else {
            1.0
        };
        let max_f0 = (sample_rate * MAX_NYQUIST_F0_RATIO).max(MIN_WAVEGUIDE_F0_HZ);
        let raw_out = audio_in.as_raw_mut();
        for slice in crate::dsp::sub_block_slicer::SubBlockSlicer::new(&block_midi, frames) {
            if !slice.events_at_start.is_empty() {
                self.dispatch_slice_midi(slice.events_at_start, sample_rate);
            }
            if slice.is_empty() {
                continue;
            }
            let slice_frames = slice.len();
            let sample_start = (slice.start_frame * chan_count).min(raw_out.len());
            let sample_end = (slice.end_frame * chan_count).min(raw_out.len());
            let slice_out = &mut raw_out[sample_start..sample_end];

            let any_poly = self.poly_voices.iter().any(|v| v.active);
            if input_silent
                && self.excitation_samples == 0
                && self.ring_hold_samples == 0
                && !any_poly
            {
                self.advance_smoothers_idle(slice_frames);
                slice_out.fill(0.0);
                continue;
            }

            let primary_audible = self.excitation_samples > 0
                || (self.ring_hold_samples > 0 && !self.primary_released);
            let voice_count = usize::from(primary_audible)
                + self
                    .poly_voices
                    .iter()
                    .filter(|v| {
                        v.active && (!v.released || v.last_peak > POLY_HEADROOM_AUDIBLE_PEAK)
                    })
                    .count();
            let poly_scale = if voice_count > 1 {
                1.0 / libm::powf(voice_count as f32, POLY_HEADROOM_EXP)
            } else {
                1.0
            };
            let poly_smoothers = PolyWaveguideSmoothers {
                damping: self.damping_smoother.clone(),
                feedback: self.feedback_smoother.clone(),
                stiffness: self.stiffness_smoother.clone(),
                pick_pos: self.pick_pos_smoother.clone(),
                tension: self.tension_smoother.clone(),
                mix: self.mix_smoother.clone(),
            };

            self.render_primary_block(
                slice_out,
                &inputs.freq,
                (slice.start_frame, slice_frames),
                chan_count,
                (sample_rate, pitch_ratio, max_f0),
                (tone_coeff, exciter_dc_pole, tension_dc_leak, body),
            );
            if any_poly {
                self.mix_poly_voices(
                    slice_out,
                    slice_frames,
                    chan_count,
                    poly_smoothers,
                    (sample_rate, pitch_ratio, max_f0),
                    (tone_coeff, exciter_dc_pole, tension_dc_leak, body),
                );
            }
            self.finalize_output_block(
                slice_out,
                slice_frames,
                chan_count,
                (output_dc_pole, inv_sr, poly_scale),
            );
        }
        self.block_midi_scratch = block_midi;
        outputs.set_out(audio_in, pool);
    }

    fn advance_smoothers_idle(&mut self, frames: usize) {
        self.freq_smoother.advance_by(frames);
        self.damping_smoother.advance_by(frames);
        self.feedback_smoother.advance_by(frames);
        self.stiffness_smoother.advance_by(frames);
        self.pick_pos_smoother.advance_by(frames);
        self.tension_smoother.advance_by(frames);
        self.mix_smoother.advance_by(frames);
        self.gain_smoother.advance_by(frames);
    }

    fn step_primary_frame_params(
        &mut self,
        hoisted: Option<(WaveguideDispersionCache, f32, f32, f32, f32)>,
        freq_mod: Option<&[f32]>,
        frame_offset: usize,
        (sample_rate, pitch_ratio, max_f0, vel_damp_scale): (f32, f32, f32, f32),
    ) -> (WaveguideDispersionCache, f32, f32, f32, f32) {
        hoisted.unwrap_or_else(|| {
            let mut sf = self.freq_smoother.next_value();
            if let Some(mb) = freq_mod
                && let Some(&df) = mb.get(frame_offset)
            {
                sf += df;
            }
            let damp = (self.damping_smoother.next_value() * vel_damp_scale).clamp(0.0, 0.995);
            let fb = self.feedback_smoother.next_value().clamp(0.0, 0.999);
            let stiff = self.stiffness_smoother.next_value();
            let pick = self.pick_pos_smoother.next_value();
            let tens = self.tension_smoother.next_value();
            let mix = self.mix_smoother.next_value();
            let raw_f0 = sf * pitch_ratio;
            let f0 = if raw_f0.is_finite() {
                raw_f0.clamp(MIN_WAVEGUIDE_F0_HZ, max_f0)
            } else {
                MIN_WAVEGUIDE_F0_HZ
            };
            (
                self.resolve_dispersion_coeffs(f0, damp, stiff, sample_rate),
                fb,
                pick,
                tens,
                mix,
            )
        })
    }

    fn compute_hoisted_primary_params(
        &mut self,
        has_freq_mod: bool,
        (sample_rate, pitch_ratio, max_f0, vel_damp_scale): (f32, f32, f32, f32),
    ) -> Option<(WaveguideDispersionCache, f32, f32, f32, f32)> {
        if has_freq_mod
            || !self.freq_smoother.is_settled()
            || !self.damping_smoother.is_settled()
            || !self.feedback_smoother.is_settled()
            || !self.stiffness_smoother.is_settled()
            || !self.pick_pos_smoother.is_settled()
            || !self.tension_smoother.is_settled()
            || !self.mix_smoother.is_settled()
        {
            return None;
        }
        let raw_f0 = self.freq_smoother.current_value * pitch_ratio;
        let f0 = if raw_f0.is_finite() {
            raw_f0.clamp(MIN_WAVEGUIDE_F0_HZ, max_f0)
        } else {
            MIN_WAVEGUIDE_F0_HZ
        };
        let damp = (self.damping_smoother.current_value * vel_damp_scale).clamp(0.0, 0.995);
        let disp = self.resolve_dispersion_coeffs(
            f0,
            damp,
            self.stiffness_smoother.current_value,
            sample_rate,
        );
        Some((
            disp,
            self.feedback_smoother.current_value.clamp(0.0, 0.999),
            self.pick_pos_smoother.current_value,
            self.tension_smoother.current_value,
            self.mix_smoother.current_value,
        ))
    }

    fn render_primary_block(
        &mut self,
        raw_out: &mut [f32],
        freq_param: &crate::graph::param::Param<'_>,
        (slice_start_frame, frames): (usize, usize),
        chan_count: usize,
        (sample_rate, pitch_ratio, max_f0): (f32, f32, f32),
        (tone_coeff, exciter_dc_pole, tension_dc_leak, body): (f32, f32, f32, WaveguideBodyCache),
    ) {
        let (exciter_lp_alpha, lp_var_comp) = velocity_exciter_lp_coeffs(
            EXCITER_LP_CUTOFF_HZ,
            self.last_velocity,
            1.0 / sample_rate,
            EXCITER_LP_REF_VAR_RATIO,
        );
        let (freq_mod, freq_stride) = (freq_param.as_option_slice(), freq_param.channels());
        let vel_damp_scale = poly::VEL_DAMP_BASE - poly::VEL_DAMP_SLOPE * self.last_velocity;
        let hoisted = self.compute_hoisted_primary_params(
            freq_mod.is_some(),
            (sample_rate, pitch_ratio, max_f0, vel_damp_scale),
        );

        let (mut block_peak, mut last_period) = (0.0_f32, 100.0_f32);
        for i in 0..frames {
            let (disp, raw_fb, s_pick, s_tension, s_mix) = self.step_primary_frame_params(
                hoisted,
                freq_mod,
                (slice_start_frame + i) * freq_stride,
                (sample_rate, pitch_ratio, max_f0, vel_damp_scale),
            );
            last_period = disp.period_samples;
            let mut s_fb = if self.primary_released {
                raw_fb * release_feedback_multiplier(disp.period_samples, sample_rate)
            } else {
                raw_fb
            };
            if self.primary_steal_rem > 0 {
                self.primary_steal_rem -= 1;
                s_fb *= STEAL_LOOP_DAMP_MULT;
            }
            let excite_active = self.excitation_samples > 0 && i >= self.onset_delay;
            let pair = self.sample_excite_pair(excite_active, lp_var_comp);
            let stereo_bridge = if chan_count >= 2 {
                let raw_l = raw_out[i * chan_count];
                let raw_r = raw_out[i * chan_count + 1];
                let in_l = if raw_l.is_finite() { raw_l } else { 0.0 };
                let in_r = if raw_r.is_finite() { raw_r } else { 0.0 };
                let mid = f32::midpoint(in_l, in_r);
                let side = (in_l - in_r) * BRIDGE_STEREO_SIDE_HALF;
                [mid + side, mid - side]
            } else {
                [0.0; 2]
            };
            for ch in 0..chan_count {
                let idx = i * chan_count + ch;
                let raw_s = raw_out[idx];
                let dry_s = if raw_s.is_finite() { raw_s } else { 0.0 };
                let bridge_in = if chan_count >= 2 && ch < 2 {
                    stereo_bridge[ch]
                } else {
                    dry_s
                };
                let p = SampleLoopParams {
                    period_samples: disp.period_samples,
                    phase_delay_samples: disp.phase_delay_samples,
                    g: disp.g,
                    lp_pole: disp.lp_pole,
                    feedback: s_fb,
                    pick_pos: s_pick,
                    tension: s_tension,
                    mix: s_mix,
                    dry_sample: dry_s,
                    tone_coeff,
                    excite_active,
                    excite_sample: pair[ch & 1],
                    exciter_lp_alpha,
                    exciter_dc_pole,
                    tension_dc_leak,
                    body,
                };
                let y = process_string_core(&mut self.channels[ch], bridge_in, &p);
                raw_out[idx] = y;
                block_peak = block_peak
                    .max(y.abs())
                    .max(self.channels[ch].lp_state.abs());
            }
            if excite_active {
                self.excitation_samples = self.excitation_samples.saturating_sub(1);
            }
        }
        self.update_primary_ring_hold(block_peak, last_period, frames, chan_count);
    }

    fn update_primary_ring_hold(
        &mut self,
        block_peak: f32,
        last_period: f32,
        frames: usize,
        chan_count: usize,
    ) {
        self.onset_delay = 0;
        if self.excitation_samples > 0 || block_peak > RING_ENERGY_SILENCE_EPSILON {
            self.ring_hold_samples = ((last_period as usize) + 64).clamp(64, DELAY_BUFFER_LEN);
        } else {
            self.ring_hold_samples = self.ring_hold_samples.saturating_sub(frames);
            if self.ring_hold_samples == 0 {
                self.primary_note = None;
                self.primary_released = false;
                for ch in self.channels.iter_mut().take(chan_count) {
                    ch.clear_loop_state();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
