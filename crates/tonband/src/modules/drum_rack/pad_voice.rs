//! Per-pad voice synthesis, custom PCM playback, and 2 ms anti-click choke ramp for `DrumRackNode`.

use crate::fast_math::{
    ext::{FastMathExt, MissingFloatExt},
    trig::{fast_cos, fast_sin},
};

/// Active playing voice instance on a drum rack pad.
#[derive(Debug, Clone)]
pub struct ActivePadVoice {
    /// Pad index (`0..128`).
    pub pad_index: usize,
    /// Current sample cursor position.
    pub sample_pos: f32,
    /// Active sample rate in Hz.
    pub sample_rate: f32,
    /// MIDI note-on velocity (`[0.0, 1.0]`).
    pub velocity: f32,
    /// Pad linear gain scalar.
    pub gain: f32,
    /// Constant-power left pan scalar.
    pub pan_l: f32,
    /// Constant-power right pan scalar.
    pub pan_r: f32,
    /// Optional choke group assignment (`0..15`).
    pub choke_group: Option<u8>,
    /// True while the voice is executing its 2 ms fast-release choke ramp.
    pub is_choking: bool,
    /// Current choke envelope amplitude (`1.0 -> 0.0` over 2 ms).
    pub choke_fade: f32,
    /// Per-sample choke decrement (`1.0 / (0.002 * sample_rate)`).
    pub choke_step: f32,
    /// Primary oscillator phase accumulator (`[0.0, 1.0)`).
    pub phase1: f32,
    /// Secondary oscillator phase accumulator (`[0.0, 1.0)`).
    pub phase2: f32,
    /// Whether this voice slot is currently active.
    pub is_active: bool,
}

impl Default for ActivePadVoice {
    fn default() -> Self {
        Self {
            pad_index: 0,
            sample_pos: 0.0,
            sample_rate: 48_000.0,
            velocity: 1.0,
            gain: 1.0,
            pan_l: core::f32::consts::FRAC_1_SQRT_2,
            pan_r: core::f32::consts::FRAC_1_SQRT_2,
            choke_group: None,
            is_choking: false,
            choke_fade: 1.0,
            choke_step: 0.01,
            phase1: 0.0,
            phase2: 0.0,
            is_active: false,
        }
    }
}

impl ActivePadVoice {
    /// Initializes and triggers the voice on `pad_index` with constant-power stereo panning.
    #[inline]
    pub fn trigger(
        &mut self,
        pad_index: usize,
        sample_rate: f32,
        velocity: f32,
        gain: f32,
        pan: f32,
        choke_group: Option<u8>,
    ) {
        self.pad_index = pad_index;
        self.sample_pos = 0.0;
        self.sample_rate = sample_rate.max(1.0);
        self.velocity = velocity;
        self.gain = gain;
        let angle = (pan + 1.0) * (core::f32::consts::PI / 4.0);
        self.pan_l = fast_cos(angle);
        self.pan_r = fast_sin(angle);
        self.choke_group = choke_group;
        self.is_choking = false;
        self.choke_fade = 1.0;
        self.phase1 = 0.0;
        self.phase2 = 0.0;
        self.is_active = true;
    }

    /// Initiates a smooth 2 ms linear fast-release choke ramp (`choke_step = 1.0 / (0.002 * sr)`).
    #[inline]
    pub fn begin_choke(&mut self, sample_rate: f32) {
        self.is_choking = true;
        let choke_samples = (0.002 * sample_rate).max(1.0);
        self.choke_step = 1.0 / choke_samples;
    }

    /// Synthesizes or reads the next stereo sample frame `(left, right)`, applying the 2 ms choke ramp.
    ///
    /// Returns `None` once the voice finishes its envelope, reaches the end of `custom_pcm`,
    /// or completes its choke ramp.
    #[inline]
    pub fn render_next_stereo(&mut self, custom_pcm: Option<&[f32]>) -> Option<(f32, f32)> {
        if !self.is_active {
            return None;
        }

        let sample_val = if let Some(pcm) = custom_pcm {
            let idx = self.sample_pos as usize;
            if idx < pcm.len() {
                let edge_gain = if pcm.len() > 128 {
                    let total_len = pcm.len() as f32;
                    let pos = self.sample_pos;
                    let fade_in_len = (0.0015 * self.sample_rate).min(total_len * 0.25);
                    let fade_out_len = (0.003 * self.sample_rate).min(total_len * 0.25);
                    let mut g = 1.0_f32;
                    if fade_in_len > 1.0 && pos < fade_in_len {
                        let t = (pos / fade_in_len).clamp(0.0, 1.0);
                        g *= 0.5 * (1.0 - fast_cos(core::f32::consts::PI * t));
                    }
                    let rem = total_len - pos;
                    if fade_out_len > 1.0 && rem < fade_out_len {
                        let t = (rem / fade_out_len).clamp(0.0, 1.0);
                        g *= 0.5 * (1.0 - fast_cos(core::f32::consts::PI * t));
                    }
                    g
                } else {
                    1.0
                };
                pcm[idx] * self.velocity * self.gain * edge_gain
            } else {
                self.is_active = false;
                return None;
            }
        } else {
            let inv_sr = 1.0 / self.sample_rate;
            let t = self.sample_pos * inv_sr;
            let role = match self.pad_index {
                35 | 36 => 0,                     // Kick
                38 | 40 => 1,                     // Snare
                42 | 44 => 2,                     // Closed Hat
                46 => 3,                          // Open Hat
                39 => 4,                          // Clap
                41 | 43 | 45 | 47 | 48 | 50 => 5, // Tom
                49 | 51 | 52 | 55 | 57 => 6,      // Cymbal
                _ => self.pad_index % 7,
            };
            let decay_time = match role {
                0 => 0.25,
                1 => 0.18,
                2 => 0.04,
                3 => 0.35,
                4 => 0.16,
                5 => 0.22,
                _ => 0.40,
            };

            let max_t = decay_time * 7.0;
            if t > max_t {
                self.is_active = false;
                return None;
            }

            let mut env = (-t / decay_time).fast_exp();
            let rem_t = max_t - t;
            if rem_t < 0.005 {
                let fade_t = (rem_t / 0.005).clamp(0.0, 1.0);
                env *= 0.5 * (1.0 - fast_cos(core::f32::consts::PI * fade_t));
            }
            let tau = core::f32::consts::TAU;
            let raw = match role {
                0 => {
                    let freq = 52.0 * (1.0 + 2.5 * (-t * 40.0).fast_exp());
                    let out = fast_sin(self.phase1 * tau);
                    self.phase1 = MissingFloatExt::fract(self.phase1 + freq * inv_sr);
                    out
                }
                1 => {
                    let freq = 185.0 * (1.0 + 0.5 * (-t * 30.0).fast_exp());
                    let body = fast_sin(self.phase1 * tau);
                    self.phase1 = (self.phase1 + freq * inv_sr).fract();
                    let wires = 0.5 * fast_sin(t * 790.0 * tau) + 0.5 * fast_sin(t * 1230.0 * tau);
                    0.6 * body + 0.4 * wires
                }
                2 => {
                    let m1 = fast_sin(t * 1120.0 * tau + 0.3 * fast_sin(t * 1490.0 * tau));
                    let m2 = fast_sin(t * 1640.0 * tau);
                    f32::midpoint(m1, m2)
                }
                3 => {
                    let m1 = fast_sin(t * 980.0 * tau + 0.25 * fast_sin(t * 1370.0 * tau));
                    let m2 = fast_sin(t * 1540.0 * tau);
                    f32::midpoint(m1, m2)
                }
                4 => {
                    let env_mod = 0.7 + 0.3 * fast_cos(t * 140.0 * tau);
                    env_mod * (0.6 * fast_sin(t * 860.0 * tau) + 0.4 * fast_sin(t * 1340.0 * tau))
                }
                5 => {
                    let base = 85.0 + (self.pad_index % 12) as f32 * 9.0;
                    let freq = base * (1.0 + 1.2 * (-t * 25.0).fast_exp());
                    let out = fast_sin(self.phase1 * tau);
                    self.phase1 = (self.phase1 + freq * inv_sr).fract();
                    out
                }
                _ => {
                    let s1 = fast_sin(t * 940.0 * tau + 0.3 * fast_sin(t * 1280.0 * tau));
                    let s2 = fast_sin(t * 1580.0 * tau);
                    0.6 * s1 + 0.4 * s2
                }
            };
            raw * env * self.velocity * self.gain
        };

        let effective_sample = if self.is_choking {
            self.choke_fade -= self.choke_step;
            if self.choke_fade <= 0.0 {
                self.is_active = false;
                0.0
            } else {
                sample_val * self.choke_fade
            }
        } else {
            sample_val
        };

        let l = effective_sample * self.pan_l;
        let r = effective_sample * self.pan_r;

        self.sample_pos += 1.0;
        if let Some(pcm) = custom_pcm
            && (self.sample_pos as usize) >= pcm.len()
        {
            self.is_active = false;
        }

        Some((l, r))
    }
}
