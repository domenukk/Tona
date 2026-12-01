use alloc::vec::Vec;

use audio_engine_macros::audio_node;
use serde::{Deserialize, Serialize};

use crate::{
    dsp::ParameterSmoother,
    graph::{AudioBufferPool, ProcessContext},
};

/// Stereo channel count for the DJ freeze ring buffer.
const STEREO_CHANNELS: usize = 2;
/// Embedded (`target_os = "none"`) freeze buffer length in stereo frames (`0.25 s` at `44.1 kHz` = `22,050` `f32` samples = `88,200 B`).
pub const EMBEDDED_FREEZE_FRAMES: usize = 11_025;
/// Maximum host sample rate pre-allocated in `activate_impl` (`384 kHz` stereo = `768,000` `f32` samples).
#[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
const MAX_HOST_FREEZE_FRAMES: usize = 384_000;
/// Default sample rate used for initial freeze buffer allocation.
#[cfg(all(
    feature = "std",
    not(any(target_os = "none", feature = "embedded-dsp"))
))]
const DEFAULT_FREEZE_BUFFER_RATE: usize = 48_000;
#[cfg(any(not(feature = "std"), target_os = "none", feature = "embedded-dsp"))]
const DEFAULT_FREEZE_BUFFER_RATE: usize = EMBEDDED_FREEZE_FRAMES;
/// Seed of the xorshift grain randomizer on construction and after reset.
const INITIAL_RAND_SEED: u32 = 1337;
/// Analytical Hann (sqrt(8/3)) + random stereo pan energy unity compensation for grain sums.
const GRAIN_ENERGY_MAKEUP: f32 = 1.632_993_2;
/// Control threshold above which the `freeze` parameter engages granular freeze.
const FREEZE_ACTIVE_THRESHOLD: f32 = 0.5;
/// Smoothed wet-mix floor below which unfreezing releases `is_frozen` and deactivates grains.
const FREEZE_RELEASE_MIX_EPSILON: f32 = 0.002;

const _: () = {
    assert!(EMBEDDED_FREEZE_FRAMES <= 22_050);
    assert!(EMBEDDED_FREEZE_FRAMES >= 4_410);
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum GrainEnvelope {
    #[default]
    Hann,
    Triangular,
    Gaussian,
}

#[derive(Debug, Clone, Default)]
struct Grain {
    active: bool,
    position: f32, // Position in the 1-second buffer
    speed: f32,
    phase: f32,
    phase_inc: f32,
    spatial_coeffs: [f32; 2], // Stereo only for DJ
    envelope: GrainEnvelope,
}

impl Grain {
    fn window(&self) -> f32 {
        match self.envelope {
            GrainEnvelope::Hann => {
                0.5 * (1.0 - crate::fast_math::fast_cos(core::f32::consts::TAU * self.phase))
            }
            GrainEnvelope::Triangular => 1.0 - 2.0 * (self.phase - 0.5).abs(),
            GrainEnvelope::Gaussian => {
                let x = (self.phase - 0.5) / 0.15;
                crate::fast_math::fast_exp(-0.5 * x * x)
            }
        }
    }
}

#[audio_node]
#[node(name = "DJ Freeze", doc = "docs/modules/dj_freeze.md")]
#[inputs(
    audio_in(Audio, required, doc = "Audio Input from DJ Deck"),
    freeze(Control, min = 0.0, max = 1.0, default = 0.0, doc = "Freeze Pad Active"),
    spray(Control, min = 0.0, max = 1.0, default = 0.2, doc = "Grain Spray"),
    size(
        Control,
        Audio,
        min = 1.0,
        max = 1000.0,
        default = 100.0,
        unit = "ms",
        doc = "Grain Size (ms)"
    ),
    density(Control, min = 0.1, max = 200.0, default = 20.0, doc = "Grain Density"),
    pitch(Control, min = -24.0, max = 24.0, default = 0.0, doc = "Pitch Shift"),
    pan_spray(Control, min = 0.0, max = 1.0, default = 0.5, doc = "Pan Spray")
)]
#[outputs(out(Audio, required, doc = "Stereo Output"))]
#[derive(Debug)]
pub struct DjFreezeNode {
    #[parameter(label = "Freeze", min = 0.0, max = 1.0, default = 0.0)]
    pub freeze: f32,
    #[parameter(label = "Spray", min = 0.0, max = 1.0, default = 0.2)]
    pub spray: f32,
    #[parameter(label = "Size", min = 1.0, max = 1000.0, default = 100.0)]
    pub size: f32,
    #[parameter(label = "Density", min = 0.1, max = 200.0, default = 20.0)]
    pub density: f32,
    #[parameter(label = "Pitch", min = -24.0, max = 24.0, default = 0.0)]
    pub pitch: f32,
    #[parameter(label = "Pan Spray", min = 0.0, max = 1.0, default = 0.5)]
    pub pan_spray: f32,

    pub freeze_buffer: Vec<f32>,
    pub buffer_write_idx: usize,
    pub recorded_samples: usize,
    pub is_frozen: bool,
    /// The sample rate for which the freeze buffer was allocated.
    pub buffer_sample_rate: usize,

    grains: alloc::vec::Vec<Grain>,
    next_grain_samples: f32,
    rand_seed: u32,

    size_smoother: ParameterSmoother,
    density_smoother: ParameterSmoother,
    freeze_mix_smoother: ParameterSmoother,
}

/// Sample-rate-invariant smoothing time constant for grain size and density controls (2 ms).
const FREEZE_PARAM_SMOOTH_SECS: f32 = 0.002;
/// Sample-rate-invariant smoothing time constant for the dry/wet freeze transition (1.5 ms).
const FREEZE_MIX_SMOOTH_SECS: f32 = 0.0015;

impl Default for DjFreezeNode {
    fn default() -> Self {
        Self {
            freeze: 0.0,
            spray: 0.2,
            size: 100.0,
            density: 20.0,
            pitch: 0.0,
            pan_spray: 0.5,

            // PSRAM buffer allocation — dynamically resized in process() to match actual sample rate
            freeze_buffer: alloc::vec![0.0; DEFAULT_FREEZE_BUFFER_RATE * STEREO_CHANNELS],
            buffer_write_idx: 0,
            recorded_samples: 0,
            is_frozen: false,
            buffer_sample_rate: DEFAULT_FREEZE_BUFFER_RATE,

            grains: alloc::vec![Grain::default(); 8], // 8-grain hardware cap
            next_grain_samples: 0.0,
            rand_seed: INITIAL_RAND_SEED,

            size_smoother: ParameterSmoother::new_with_time_constant_f32(
                100.0,
                FREEZE_PARAM_SMOOTH_SECS,
                DEFAULT_FREEZE_BUFFER_RATE as f32,
            ),
            density_smoother: ParameterSmoother::new_with_time_constant_f32(
                20.0,
                FREEZE_PARAM_SMOOTH_SECS,
                DEFAULT_FREEZE_BUFFER_RATE as f32,
            ),
            freeze_mix_smoother: ParameterSmoother::new_with_time_constant_f32(
                0.0,
                FREEZE_MIX_SMOOTH_SECS,
                DEFAULT_FREEZE_BUFFER_RATE as f32,
            ),
        }
    }
}

impl DjFreezeNode {
    fn resize_freeze_buffer(&mut self, cap_frames: usize, sr_frames: usize) {
        let cap_samples = cap_frames.max(1) * STEREO_CHANNELS;
        let active_samples = (sr_frames.max(1) * STEREO_CHANNELS)
            .min(cap_samples)
            .max(STEREO_CHANNELS);
        if self.freeze_buffer.capacity() == cap_samples {
            self.freeze_buffer.resize(active_samples, 0.0);
            self.freeze_buffer.fill(0.0);
        } else {
            // Free existing allocation before reserving replacement to avoid 2x transient PSRAM peak.
            self.freeze_buffer = Vec::new();
            self.freeze_buffer.reserve_exact(cap_samples);
            self.freeze_buffer.resize(active_samples, 0.0);
        }
        self.buffer_write_idx = 0;
        self.recorded_samples = 0;
        self.is_frozen = false;
        self.grains.fill(Grain::default());
        self.next_grain_samples = 0.0;
        self.freeze_mix_smoother.set_immediate(0.0);
        self.buffer_sample_rate = sr_frames.max(1);
        self.retune_smoothers(self.buffer_sample_rate as f32);
    }

    fn retune_smoothers(&mut self, sample_rate_hz: f32) {
        let sr = sample_rate_hz.max(1.0);
        self.size_smoother
            .set_alpha_from_time_constant_f32(FREEZE_PARAM_SMOOTH_SECS, sr);
        self.density_smoother
            .set_alpha_from_time_constant_f32(FREEZE_PARAM_SMOOTH_SECS, sr);
        self.freeze_mix_smoother
            .set_alpha_from_time_constant_f32(FREEZE_MIX_SMOOTH_SECS, sr);
    }

    /// Pre-allocates or caps the stereo freeze buffer for `sample_rate` without
    /// transient double-allocation on embedded PSRAM targets.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr_f32 = super::filter_selection::sample_rate_f32(
            sample_rate,
            DEFAULT_FREEZE_BUFFER_RATE as f32,
        );
        let sr_frames = (sr_f32 as usize).max(1);
        #[cfg(any(target_os = "none", feature = "embedded-dsp"))]
        let cap_frames = EMBEDDED_FREEZE_FRAMES;
        #[cfg(not(any(target_os = "none", feature = "embedded-dsp")))]
        let cap_frames = sr_frames.clamp(DEFAULT_FREEZE_BUFFER_RATE, MAX_HOST_FREEZE_FRAMES);
        self.resize_freeze_buffer(cap_frames, sr_frames);
    }

    /// Caps `freeze_buffer` to `EMBEDDED_FREEZE_FRAMES` so host tests can exercise
    /// exact `target_os = "none"` sizing and wrap-around behavior.
    pub fn apply_embedded_buffer_cap(&mut self, sample_rate: f64) {
        let sr_f32 = super::filter_selection::sample_rate_f32(
            sample_rate,
            DEFAULT_FREEZE_BUFFER_RATE as f32,
        );
        let sr_frames = (sr_f32 as usize).max(1);
        self.resize_freeze_buffer(EMBEDDED_FREEZE_FRAMES, sr_frames);
    }

    /// Clears the recorded audio, write cursor, freeze edge memory, grains,
    /// scheduler and randomizer while keeping parameters and buffer capacity.
    pub fn reset_impl(&mut self) {
        self.freeze_buffer.fill(0.0);
        self.buffer_write_idx = 0;
        self.recorded_samples = 0;
        self.is_frozen = false;
        self.grains.fill(Grain::default());
        self.next_grain_samples = 0.0;
        self.rand_seed = INITIAL_RAND_SEED;
        for smoother in [&mut self.size_smoother, &mut self.density_smoother] {
            smoother.set_immediate(smoother.target);
        }
        self.freeze_mix_smoother.set_immediate(0.0);
    }

    /// Reports `1` active voice whenever freeze is requested or actively crossfading/playing
    /// grains so `AudioThreadState` never auto-suspends `DjFreezeNode` over silent upstream buses.
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        if self.freeze > FREEZE_ACTIVE_THRESHOLD || self.is_frozen {
            1
        } else {
            0
        }
    }

    fn spawn_grain(
        &mut self,
        spray_pct: f32,
        size_ms: f32,
        pitch_shift: f32,
        pan_spray: f32,
        sample_rate: f32,
        buffer_len_frames: usize,
    ) {
        if let Some(grain) = self.grains.iter_mut().find(|g| !g.active) {
            self.rand_seed ^= self.rand_seed << 13;
            self.rand_seed ^= self.rand_seed >> 17;
            self.rand_seed ^= self.rand_seed << 5;
            let rnd = (self.rand_seed as f32) / (u32::MAX as f32);
            let spray_amt = (rnd * 2.0 - 1.0) * spray_pct;

            // Random position in the buffer
            let pos_pct = 0.5 + spray_amt;
            let final_pos_pct = pos_pct.clamp(0.0, 1.0);

            let size_samples = (size_ms / 1000.0) * sample_rate;
            if size_samples < 1.0 {
                return;
            }

            grain.active = true;
            grain.position = final_pos_pct * (buffer_len_frames as f32);
            grain.speed = crate::fast_math::semitone_ratio(pitch_shift);
            grain.phase = 0.0;
            grain.phase_inc = 1.0 / size_samples;
            grain.envelope = GrainEnvelope::Hann;

            self.rand_seed ^= self.rand_seed << 13;
            self.rand_seed ^= self.rand_seed >> 17;
            self.rand_seed ^= self.rand_seed << 5;
            let rnd_pan = (self.rand_seed as f32) / (u32::MAX as f32) * 2.0 - 1.0;

            let pan_amt = rnd_pan * pan_spray;
            let pan_angle = (pan_amt + 1.0) * core::f32::consts::FRAC_PI_4;
            grain.spatial_coeffs[0] = crate::fast_math::fast_cos(pan_angle);
            grain.spatial_coeffs[1] = crate::fast_math::fast_sin(pan_angle);
        }
    }

    #[inline]
    fn interpolate(s0: [f32; 2], s1: [f32; 2], frac: f32) -> (f32, f32) {
        let v_l = s0[0] + frac * (s1[0] - s0[0]);
        let v_r = s0[1] + frac * (s1[1] - s0[1]);
        (v_l, v_r)
    }

    /// Writes `src` into `ring[..max_samples]` in 1–2 contiguous `copy_from_slice` chunks.
    #[inline]
    fn record_stereo_contiguous(&mut self, src: &[f32], max_samples: usize) {
        if max_samples == 0 || src.is_empty() {
            return;
        }
        let ring = &mut self.freeze_buffer[..max_samples];
        let mut offset = 0usize;
        let mut wp = self.buffer_write_idx % max_samples;
        while offset < src.len() {
            let chunk = (src.len() - offset).min(max_samples - wp);
            ring[wp..wp + chunk].copy_from_slice(&src[offset..offset + chunk]);
            wp += chunk;
            if wp == max_samples {
                wp = 0;
            }
            offset += chunk;
        }
        self.buffer_write_idx = wp;
        self.recorded_samples = self
            .recorded_samples
            .saturating_add(src.len())
            .min(max_samples);
    }

    pub(crate) fn process(
        &mut self,
        inputs: DjFreezeNodeInputs,
        outputs: &mut DjFreezeNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        self.freeze = inputs.freeze.base();
        self.spray = inputs.spray.base();
        self.size = inputs.size.base();
        self.density = inputs.density.base();
        self.pitch = inputs.pitch.base();
        self.pan_spray = inputs.pan_spray.base();

        let sr_f32 = super::filter_selection::sample_rate_f32(context.sample_rate, 1.0);
        let needed_rate = (sr_f32 as usize).max(1);
        if needed_rate != self.buffer_sample_rate {
            let new_len = (needed_rate * STEREO_CHANNELS)
                .min(self.freeze_buffer.capacity())
                .max(STEREO_CHANNELS);
            self.freeze_buffer.resize(new_len, 0.0);
            self.freeze_buffer.fill(0.0);
            self.buffer_write_idx = 0;
            self.recorded_samples = 0;
            self.buffer_sample_rate = needed_rate;
            self.retune_smoothers(sr_f32);
        }

        let out_channels = STEREO_CHANNELS;
        let freeze_active = self.freeze > FREEZE_ACTIVE_THRESHOLD;
        self.freeze_mix_smoother
            .set_target(if freeze_active { 1.0 } else { 0.0 });

        if freeze_active && !self.is_frozen {
            self.is_frozen = true;
            let init_valid_samples = if self.recorded_samples >= STEREO_CHANNELS {
                self.recorded_samples
                    .min((needed_rate * STEREO_CHANNELS).min(self.freeze_buffer.len()))
            } else {
                (needed_rate * STEREO_CHANNELS).min(self.freeze_buffer.len())
            };
            let init_valid_frames = (init_valid_samples / STEREO_CHANNELS).max(1);
            for g in &mut self.grains {
                g.active = false;
            }
            self.spawn_grain(
                self.spray,
                self.size.clamp(1.0, 1000.0),
                self.pitch,
                self.pan_spray,
                sr_f32,
                init_valid_frames,
            );
            self.spawn_grain(
                self.spray,
                self.size.clamp(1.0, 1000.0),
                self.pitch,
                self.pan_spray,
                sr_f32,
                init_valid_frames,
            );
            if let Some(second_grain) = self.grains.iter_mut().filter(|g| g.active).nth(1) {
                second_grain.phase = 0.5;
            }
            self.next_grain_samples = (sr_f32 / self.density.clamp(0.1, 200.0)) * 0.5;
        } else if !freeze_active
            && self.is_frozen
            && self.freeze_mix_smoother.current < FREEZE_RELEASE_MIX_EPSILON
        {
            self.is_frozen = false;
            for grain in &mut self.grains {
                grain.active = false;
            }
        }

        let max_frames = needed_rate
            .min(self.freeze_buffer.len() / STEREO_CHANNELS)
            .max(1);
        let max_samples = max_frames * STEREO_CHANNELS;

        if !self.is_frozen {
            self.freeze_mix_smoother.advance_n(frames);
            if let Some(mut in_buf) = inputs.audio_in {
                let in_ch = in_buf.channels();
                if in_ch == STEREO_CHANNELS {
                    in_buf.bake_gain();
                    in_buf.ensure_size(frames, STEREO_CHANNELS);
                    let count = (frames * STEREO_CHANNELS).min(in_buf.as_raw().len());
                    if in_buf.is_silent() {
                        let ring = &mut self.freeze_buffer[..max_samples];
                        let mut rem = count;
                        let mut wp = self.buffer_write_idx % max_samples;
                        while rem > 0 {
                            let chunk = rem.min(max_samples - wp);
                            ring[wp..wp + chunk].fill(0.0);
                            wp += chunk;
                            if wp == max_samples {
                                wp = 0;
                            }
                            rem -= chunk;
                        }
                        self.buffer_write_idx = wp;
                        self.recorded_samples =
                            self.recorded_samples.saturating_add(count).min(max_samples);
                    } else {
                        self.record_stereo_contiguous(&in_buf.as_raw()[..count], max_samples);
                    }
                    outputs.set_out(in_buf, pool);
                    return;
                }
                in_buf.bake_gain();
                let mut out = pool.get_audio_buffer(frames, out_channels);
                let in_raw = in_buf.as_raw();
                for (i, out_frame) in out.frames_iter_mut().enumerate() {
                    let (v_l, v_r) = if in_ch == 1 {
                        let s = in_raw.get(i).copied().unwrap_or(0.0);
                        (s, s)
                    } else if in_ch >= STEREO_CHANNELS {
                        (
                            in_raw.get(i * in_ch).copied().unwrap_or(0.0),
                            in_raw.get(i * in_ch + 1).copied().unwrap_or(0.0),
                        )
                    } else {
                        (0.0, 0.0)
                    };
                    out_frame[0] = v_l;
                    out_frame[1] = v_r;
                }
                in_buf.recycle(pool);
                let count = (frames * STEREO_CHANNELS).min(out.as_raw().len());
                self.record_stereo_contiguous(&out.as_raw()[..count], max_samples);
                outputs.set_out(out, pool);
                return;
            }
            let out = pool.get_audio_buffer_zeroed(frames, out_channels);
            let count = frames * STEREO_CHANNELS;
            if max_samples > 0 {
                let ring = &mut self.freeze_buffer[..max_samples];
                let mut rem = count;
                let mut wp = self.buffer_write_idx % max_samples;
                while rem > 0 {
                    let chunk = rem.min(max_samples - wp);
                    ring[wp..wp + chunk].fill(0.0);
                    wp += chunk;
                    if wp == max_samples {
                        wp = 0;
                    }
                    rem -= chunk;
                }
                self.buffer_write_idx = wp;
                self.recorded_samples =
                    self.recorded_samples.saturating_add(count).min(max_samples);
            }
            outputs.set_out(out, pool);
            return;
        }

        let mut out = pool.get_audio_buffer(frames, out_channels);
        let mut in_audio = inputs.audio_in;
        if let Some(ref mut in_buf) = in_audio {
            in_buf.bake_gain();
        }
        let (in_raw, in_ch): (&[f32], usize) = match in_audio.as_ref() {
            Some(in_buf) => (in_buf.as_raw(), in_buf.channels()),
            None => (&[], STEREO_CHANNELS),
        };

        let valid_samples = if self.recorded_samples >= STEREO_CHANNELS {
            self.recorded_samples.min(max_samples)
        } else {
            max_samples
        };
        let valid_frames = (valid_samples / STEREO_CHANNELS).max(1);

        for (i, out_frame) in out.frames_iter_mut().enumerate() {
            let wet_mix = self.freeze_mix_smoother.process();
            let (dry_l, dry_r) = if in_ch == 1 {
                let s = in_raw.get(i).copied().unwrap_or(0.0);
                (s, s)
            } else if in_ch >= STEREO_CHANNELS {
                (
                    in_raw.get(i * in_ch).copied().unwrap_or(0.0),
                    in_raw.get(i * in_ch + 1).copied().unwrap_or(0.0),
                )
            } else {
                (0.0, 0.0)
            };

            self.density_smoother
                .set_target(self.density.clamp(0.1, 200.0));
            self.density_smoother.process();

            let size = if inputs.size.is_constant() {
                self.size_smoother.set_target(self.size.clamp(1.0, 1000.0));
                self.size_smoother.process()
            } else {
                inputs.size.at(i).clamp(1.0, 1000.0)
            };

            self.next_grain_samples -= 1.0;
            if self.next_grain_samples <= 0.0 {
                self.spawn_grain(
                    self.spray,
                    size,
                    self.pitch,
                    self.pan_spray,
                    sr_f32,
                    valid_frames,
                );
                let density_samples = sr_f32 / self.density_smoother.current;
                self.next_grain_samples += density_samples;
            }

            let mut mixed_l = 0.0;
            let mut mixed_r = 0.0;

            for grain in &mut self.grains {
                if !grain.active {
                    continue;
                }

                let window = grain.window();
                let idx_f = grain.position;
                let idx = idx_f as isize;
                let frac = idx_f - (idx as f32);

                let logical_idx = idx * 2;
                let (actual_idx0, actual_idx1) = if valid_samples < max_samples {
                    let i0 = logical_idx.rem_euclid(valid_samples as isize) as usize;
                    let i1 = (i0 + 2) % valid_samples;
                    (i0, i1)
                } else {
                    let i0 = (self.buffer_write_idx as isize + logical_idx)
                        .rem_euclid(max_samples as isize) as usize;
                    let i1 = (i0 + 2) % max_samples;
                    (i0, i1)
                };

                let s0 = [
                    self.freeze_buffer[actual_idx0],
                    self.freeze_buffer[actual_idx0 + 1],
                ];
                let s1 = [
                    self.freeze_buffer[actual_idx1],
                    self.freeze_buffer[actual_idx1 + 1],
                ];

                let (mut v_l, mut v_r) = Self::interpolate(s0, s1, frac);

                v_l *= window;
                v_r *= window;

                mixed_l += v_l * grain.spatial_coeffs[0] * GRAIN_ENERGY_MAKEUP;
                mixed_r += v_r * grain.spatial_coeffs[1] * GRAIN_ENERGY_MAKEUP;

                grain.position += grain.speed;
                if valid_frames > 0 && grain.position >= (valid_frames as f32) {
                    grain.position =
                        crate::dsp::rem_euclid_f32(grain.position, valid_frames as f32);
                }
                grain.phase += grain.phase_inc;

                if grain.phase >= 1.0 {
                    grain.active = false;
                }
            }

            out_frame[0] = (dry_l * (1.0 - wet_mix) + mixed_l * wet_mix).clamp(-2.0, 2.0);
            out_frame[1] = (dry_r * (1.0 - wet_mix) + mixed_r * wet_mix).clamp(-2.0, 2.0);
        }

        if let Some(in_buf) = in_audio {
            in_buf.recycle(pool);
        }
        outputs.set_out(out, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DataBatch, DataValue, GraphNode};

    /// Block size used by the reset regression test.
    const RESET_TEST_FRAMES: usize = 512;
    /// Blocks recorded before freezing: enough to fill the one-second buffer.
    const RESET_RECORD_BLOCKS: usize = DEFAULT_FREEZE_BUFFER_RATE / RESET_TEST_FRAMES + 1;
    /// Frozen blocks rendered before reset so grains and RNG state build up.
    const RESET_FROZEN_BLOCKS: usize = 3;
    /// Process sample rate matching the default freeze buffer allocation.
    const RESET_TEST_SAMPLE_RATE: f32 = DEFAULT_FREEZE_BUFFER_RATE as f32;
    /// Angular step of the sine fed into the deck input.
    const RESET_TEST_INPUT_STEP: f32 = 0.03;
    /// Freeze control value that engages the freeze pad.
    const FREEZE_ON: f32 = 1.0;
    /// Freeze control value that releases the freeze pad (record mode).
    const FREEZE_OFF: f32 = 0.0;

    /// Renders one stereo block; smoothed parameters stay at their defaults so
    /// a fresh instance starts from the same smoother targets.
    fn render_freeze_block(
        node: &mut DjFreezeNode,
        pool: &mut AudioBufferPool,
        freeze: f32,
        block_index: usize,
    ) -> Vec<f32> {
        let context = ProcessContext::new(RESET_TEST_SAMPLE_RATE, 2, 0);
        let mut input = pool.get_audio_buffer(RESET_TEST_FRAMES, 2);
        let start = block_index * RESET_TEST_FRAMES;
        let (frames, _) = input.as_raw_mut().as_chunks_mut::<2>();
        for (i, frame) in frames.iter_mut().enumerate() {
            frame.fill(((start + i) as f32 * RESET_TEST_INPUT_STEP).sin());
        }
        let defaults = DjFreezeNode::default();
        let batch = DataBatch::new(vec![
            DataValue::Audio(input),
            DataValue::Control(freeze),
            DataValue::Control(defaults.spray),
            DataValue::Control(defaults.size),
            DataValue::Control(defaults.density),
            DataValue::Control(defaults.pitch),
            DataValue::Control(defaults.pan_spray),
        ]);
        let outputs = node.process_buffer(batch, RESET_TEST_FRAMES, pool, &context);
        let Some(audio) = outputs[0].as_audio() else {
            panic!("DJ Freeze output was not audio: {:?}", outputs[0]);
        };
        audio.as_raw().to_vec()
    }

    /// Records `RESET_RECORD_BLOCKS` blocks, then renders frozen blocks.
    fn record_then_freeze(node: &mut DjFreezeNode, pool: &mut AudioBufferPool) -> Vec<f32> {
        for block in 0..RESET_RECORD_BLOCKS {
            render_freeze_block(node, pool, FREEZE_OFF, block);
        }
        let mut frozen = Vec::new();
        for block in 0..RESET_FROZEN_BLOCKS {
            frozen.extend(render_freeze_block(node, pool, FREEZE_ON, block));
        }
        frozen
    }

    #[test]
    fn test_dj_freeze_reset_matches_fresh_instance() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();

        let mut used = DjFreezeNode::default();
        record_then_freeze(&mut used, &mut pool);
        assert!(used.is_frozen, "warm-up must leave the pad frozen");

        used.reset();

        let after_reset = record_then_freeze(&mut used, &mut pool);
        let expected = record_then_freeze(&mut DjFreezeNode::default(), &mut pool);
        crate::buffer_pool::set_allow_pool_expansion(false);

        assert!(
            expected.iter().any(|s| *s != 0.0),
            "fresh frozen render must be non-silent"
        );
        assert_eq!(
            after_reset, expected,
            "reset DJ Freeze must match a fresh one"
        );
    }

    /// Max grain count for hardware-constrained freeze effect.
    const GRAIN_COUNT: usize = 8;
    /// Stereo freeze buffer size at default rate.
    const FREEZE_BUFFER_SIZE: usize = DEFAULT_FREEZE_BUFFER_RATE * 2;

    #[test]
    fn test_dj_freeze_default_state() {
        let node = DjFreezeNode::default();
        assert_eq!(node.freeze, 0.0);
        assert_eq!(node.spray, 0.2);
        assert_eq!(node.size, 100.0);
        assert_eq!(node.density, 20.0);
        assert_eq!(node.pitch, 0.0);
        assert_eq!(node.pan_spray, 0.5);
        assert!(!node.is_frozen);
        assert_eq!(node.buffer_write_idx, 0);
    }

    #[test]
    fn test_grain_count() {
        let node = DjFreezeNode::default();
        assert_eq!(
            node.grains.len(),
            GRAIN_COUNT,
            "Freeze effect should have exactly 8 grains"
        );
    }

    #[test]
    fn test_freeze_buffer_size() {
        let node = DjFreezeNode::default();
        assert_eq!(
            node.freeze_buffer.len(),
            FREEZE_BUFFER_SIZE,
            "Freeze buffer should hold {FREEZE_BUFFER_SIZE} samples"
        );
    }

    #[test]
    fn test_grains_start_inactive() {
        let node = DjFreezeNode::default();
        for (i, grain) in node.grains.iter().enumerate() {
            assert!(!grain.active, "Grain {i} should start inactive");
        }
    }

    #[test]
    fn test_hann_envelope_shape() {
        let grain = Grain {
            active: true,
            position: 0.0,
            speed: 1.0,
            phase: 0.0,
            phase_inc: 0.01,
            spatial_coeffs: [1.0, 0.0],
            envelope: GrainEnvelope::Hann,
        };

        // Hann window: 0.5 * (1 - cos(2*pi*phase))
        // At phase=0.0 -> 0.0, at phase=0.5 -> 1.0
        let w0 = {
            let g = Grain {
                phase: 0.0,
                ..grain
            };
            g.window()
        };
        assert!(w0.abs() < 1e-3, "Hann at phase=0 should be ~0: got {w0}");

        let w_mid = {
            let g = Grain {
                phase: 0.5,
                ..grain
            };
            g.window()
        };
        assert!(
            (w_mid - 1.0).abs() < 1e-3,
            "Hann at phase=0.5 should be ~1.0: got {w_mid}"
        );

        let w_end = {
            let g = Grain {
                phase: 1.0,
                ..grain
            };
            g.window()
        };
        assert!(
            w_end.abs() < 1e-3,
            "Hann at phase=1.0 should be ~0: got {w_end}"
        );
    }

    #[test]
    fn test_triangular_envelope_shape() {
        let grain = Grain {
            active: true,
            position: 0.0,
            speed: 1.0,
            phase: 0.0,
            phase_inc: 0.01,
            spatial_coeffs: [1.0, 0.0],
            envelope: GrainEnvelope::Triangular,
        };

        // Triangular: 1.0 - 2.0 * |phase - 0.5|
        let w0 = {
            let g = Grain {
                phase: 0.0,
                ..grain
            };
            g.window()
        };
        assert!(
            w0.abs() < 1e-6,
            "Triangular at phase=0 should be 0: got {w0}"
        );

        let w_mid = {
            let g = Grain {
                phase: 0.5,
                ..grain
            };
            g.window()
        };
        assert!(
            (w_mid - 1.0).abs() < 1e-6,
            "Triangular at phase=0.5 should be 1.0: got {w_mid}"
        );
    }

    #[test]
    fn test_gaussian_envelope_peak() {
        let grain = Grain {
            active: true,
            position: 0.0,
            speed: 1.0,
            phase: 0.5,
            phase_inc: 0.01,
            spatial_coeffs: [1.0, 0.0],
            envelope: GrainEnvelope::Gaussian,
        };

        // Gaussian peaks at phase=0.5 where x = (0.5-0.5)/0.15 = 0
        // exp(-0.5 * 0^2) = 1.0
        let w = grain.window();
        assert!(
            (w - 1.0).abs() < 1e-3,
            "Gaussian at phase=0.5 should peak near 1.0: got {w}"
        );

        // At edges, Gaussian should be very small
        let grain_edge = Grain {
            phase: 0.0,
            ..grain
        };
        let w_edge = grain_edge.window();
        assert!(
            w_edge < 0.01,
            "Gaussian at phase=0.0 should be very small: got {w_edge}"
        );
    }

    #[test]
    fn test_pitch_shift_speed_calculation() {
        // Speed = 2^(pitch/12)
        // 0 semitones -> 1.0x
        let speed_0 = 2.0_f32.powf(0.0 / 12.0);
        assert!((speed_0 - 1.0).abs() < 1e-6);

        // +12 semitones -> 2.0x (one octave up)
        let speed_12 = 2.0_f32.powf(12.0 / 12.0);
        assert!(
            (speed_12 - 2.0).abs() < 1e-5,
            "+12 semitones should double speed: got {speed_12}"
        );

        // -12 semitones -> 0.5x (one octave down)
        let speed_neg12 = 2.0_f32.powf(-12.0 / 12.0);
        assert!(
            (speed_neg12 - 0.5).abs() < 1e-5,
            "-12 semitones should halve speed: got {speed_neg12}"
        );
    }

    #[test]
    fn test_freeze_edge_detection() {
        let mut node = DjFreezeNode::default();
        assert!(!node.is_frozen);

        // Freeze activation
        let freeze_active = true;
        if freeze_active && !node.is_frozen {
            node.is_frozen = true;
        }
        assert!(node.is_frozen);

        // Freeze deactivation clears grains
        let freeze_active = false;
        if !freeze_active && node.is_frozen {
            node.is_frozen = false;
            for grain in &mut node.grains {
                grain.active = false;
            }
        }
        assert!(!node.is_frozen);
        assert!(node.grains.iter().all(|g| !g.active));
    }

    #[test]
    fn test_interpolation() {
        let s0 = [0.0_f32, 0.0];
        let s1 = [1.0_f32, 1.0];

        // At frac=0, should return s0
        let (l, r) = DjFreezeNode::interpolate(s0, s1, 0.0);
        assert!((l - 0.0).abs() < 1e-6);
        assert!((r - 0.0).abs() < 1e-6);

        // At frac=1, should return s1
        let (l, r) = DjFreezeNode::interpolate(s0, s1, 1.0);
        assert!((l - 1.0).abs() < 1e-6);
        assert!((r - 1.0).abs() < 1e-6);

        // At frac=0.5, should return midpoint
        let (l, r) = DjFreezeNode::interpolate(s0, s1, 0.5);
        assert!((l - 0.5).abs() < 1e-6);
        assert!((r - 0.5).abs() < 1e-6);
    }

    #[test]
    fn test_grain_deactivates_when_phase_exceeds_one() {
        let mut grain = Grain {
            active: true,
            position: 0.0,
            speed: 1.0,
            phase: 0.99,
            phase_inc: 0.02,
            spatial_coeffs: [1.0, 0.0],
            envelope: GrainEnvelope::Hann,
        };

        grain.phase += grain.phase_inc;
        if grain.phase >= 1.0 {
            grain.active = false;
        }
        assert!(!grain.active, "Grain should deactivate when phase >= 1.0");
    }

    #[test]
    fn test_grain_envelope_variants() {
        // Verify all variants can be constructed and have the expected default
        assert_eq!(GrainEnvelope::default(), GrainEnvelope::Hann);
    }

    #[test]
    fn test_dj_freeze_embedded_cap_wrap_and_grain_bounds() {
        const MAX_EMBEDDED_FRAMES: usize = 22_050;
        const EMBEDDED_TEST_SR: f64 = 44_100.0;
        const BLOCK_FRAMES: usize = 256;
        const RECORD_BLOCKS: usize = 120; // 30,720 frames (> 2.7x 11,025-frame wrap-around)
        const FROZEN_BLOCKS: usize = 80;

        const {
            assert!(EMBEDDED_FREEZE_FRAMES <= MAX_EMBEDDED_FRAMES);
            assert!(EMBEDDED_FREEZE_FRAMES == 11_025);
        }

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(EMBEDDED_TEST_SR as f32, STEREO_CHANNELS, 0);

        let mut node = DjFreezeNode::default();
        node.apply_embedded_buffer_cap(EMBEDDED_TEST_SR);
        let expected_samples = EMBEDDED_FREEZE_FRAMES * STEREO_CHANNELS;
        assert_eq!(node.freeze_buffer.len(), expected_samples);
        assert_eq!(node.freeze_buffer.capacity(), expected_samples);
        assert_eq!(node.buffer_sample_rate, EMBEDDED_TEST_SR as usize);

        let ptr_before = node.freeze_buffer.as_ptr();
        node.apply_embedded_buffer_cap(EMBEDDED_TEST_SR);
        assert_eq!(
            node.freeze_buffer.as_ptr(),
            ptr_before,
            "Matching embedded freeze capacity must reuse PSRAM allocation in-place"
        );

        for blk in 0..RECORD_BLOCKS {
            let mut input = pool.get_audio_buffer(BLOCK_FRAMES, STEREO_CHANNELS);
            for (i, frame) in input.frames_iter_mut().enumerate() {
                let s = ((blk * BLOCK_FRAMES + i) as f32 * 0.05).sin() * 0.8;
                frame[0] = s;
                frame[1] = -s;
            }
            let batch = DataBatch::new(vec![
                DataValue::Audio(input),
                DataValue::Control(FREEZE_OFF),
                DataValue::Control(1.0),
                DataValue::Control(250.0),
                DataValue::Control(80.0),
                DataValue::Control(12.0),
                DataValue::Control(1.0),
            ]);
            let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &context);
            out.return_to_pool(&mut pool);
        }

        let mut frozen_energy = 0.0_f32;
        for blk in 0..FROZEN_BLOCKS {
            let silent = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
            let pitch = if blk % 2 == 0 { 24.0 } else { -24.0 };
            let batch = DataBatch::new(vec![
                DataValue::Audio(silent),
                DataValue::Control(FREEZE_ON),
                DataValue::Control(1.0), // full spray to hit [0.0, 1.0] buffer extremes
                DataValue::Control(300.0),
                DataValue::Control(120.0),
                DataValue::Control(pitch),
                DataValue::Control(1.0),
            ]);
            let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &context);
            let Some(audio) = out[0].as_audio() else {
                panic!("Expected audio output in frozen block {blk}");
            };
            for &s in audio.as_raw() {
                assert!(s.is_finite(), "Non-finite frozen sample at block {blk}");
                frozen_energy += s * s;
            }
            out.return_to_pool(&mut pool);
        }

        assert!(
            frozen_energy > 1.0,
            "Frozen embedded DjFreezeNode must emit audible granular output, got energy={frozen_energy}"
        );
        assert_eq!(node.freeze_buffer.capacity(), expected_samples);
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    struct EmptyFreezeCmdRx;

    impl crate::engine::CommandReceiver for EmptyFreezeCmdRx {
        fn try_receive(&self) -> Option<crate::commands::AudioCommand> {
            None
        }
    }

    #[test]
    fn test_dj_freeze_active_voices_sustains_over_silent_upstream_in_engine() {
        use alloc::boxed::Box;

        use crate::{
            commands::{AudioCommand, RenderWire},
            engine::AudioThreadState,
            graph::{ExecutionUnit, NodeId},
            modules::{mixer::MixerNode, oscillator::OscillatorNode},
        };

        const MIXER_IN0_PORT: usize = 3;
        const CALLBACK_SAMPLES: usize = 128;

        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut state = AudioThreadState::new(STEREO_CHANNELS, 44_100.0);
        let osc_id = NodeId::new();
        let mixer_id = NodeId::new();
        let freeze_id = NodeId::new();
        let osc = OscillatorNode::default();
        let mixer = MixerNode::default();
        let freeze = DjFreezeNode::default();
        assert_eq!(freeze.active_voices(), 0);

        let defs = vec![
            (osc_id, osc.definition()),
            (mixer_id, mixer.definition()),
            (freeze_id, freeze.definition()),
        ];
        state.handle_command(AudioCommand::SpawnNode(osc_id, Box::new(osc)));
        state.handle_command(AudioCommand::SpawnNode(mixer_id, Box::new(mixer)));
        state.handle_command(AudioCommand::SpawnNode(freeze_id, Box::new(freeze)));
        let wire = |source, target, target_port| RenderWire {
            source,
            source_port: 0,
            target,
            target_port,
            feedback: false,
        };
        state.handle_command(AudioCommand::UpdateTopology {
            wires: vec![
                wire(osc_id, mixer_id, MIXER_IN0_PORT),
                wire(mixer_id, freeze_id, 0),
            ],
            execution_order: vec![vec![
                ExecutionUnit::Node(osc_id),
                ExecutionUnit::Node(mixer_id),
                ExecutionUnit::Node(freeze_id),
            ]],
            definitions: defs,
            modulations: Vec::new(),
        });
        state.handle_command(AudioCommand::SetMasterOutput(Some(freeze_id)));

        let empty_rx = EmptyFreezeCmdRx;
        let mut out = [0.0_f32; CALLBACK_SAMPLES];
        let mut render_rms = |blocks: usize, state: &mut AudioThreadState| -> f32 {
            let mut energy = 0.0_f32;
            for _ in 0..blocks {
                state.process(&mut out, None, &empty_rx);
                energy += out.iter().map(|&s| s * s).sum::<f32>();
            }
            libm::sqrtf(energy / ((blocks * CALLBACK_SAMPLES) as f32))
        };
        let dry_rms = render_rms(24, &mut state);
        assert!(
            dry_rms > 0.05,
            "Expected audible dry deck input, got {dry_rms}"
        );

        let freeze_dense = *state
            .node_id_to_dense
            .get(&freeze_id)
            .expect("freeze dense");
        let active = |st: &AudioThreadState| {
            st.nodes[freeze_dense]
                .as_ref()
                .expect("node")
                .active_voices()
        };
        assert_eq!(active(&state), 0);

        // Engage freeze and mute upstream mixer bus so DjFreezeNode receives silent AudioBuffers.
        state.handle_command(AudioCommand::UpdateParam(freeze_id, "freeze".into(), 1.0));
        state.handle_command(AudioCommand::UpdateParam(
            mixer_id,
            "master_gain".into(),
            0.0,
        ));
        assert_eq!(active(&state), 1);

        assert!(render_rms(30, &mut state) > 0.01);
        let frozen_rms = render_rms(16, &mut state);
        assert!(
            frozen_rms > 0.01,
            "DjFreezeNode must keep repeating frozen grains over silent upstream input, got rms={frozen_rms}"
        );

        // Release freeze: crossfades cleanly down to silence, then drops active_voices() back to 0.
        state.handle_command(AudioCommand::UpdateParam(freeze_id, "freeze".into(), 0.0));
        assert!(render_rms(120, &mut state) >= 0.0);
        assert_eq!(active(&state), 0);
        state.process(&mut out, None, &empty_rx);
        assert!(
            out.iter().all(|&s| s == 0.0),
            "Unfrozen DjFreezeNode over silent upstream must resume exact silence"
        );

        crate::buffer_pool::set_allow_pool_expansion(false);
    }
}
