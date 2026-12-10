//! Shared polyphonic fallback synthesizer used by both the `TonaRack` VST3 and CLAP plugin
//! wrappers (`MIT OR Apache-2.0`).
//!
//! All patch-derived coefficients — including the state-variable filter tangent `(π·fc/sr).tan()`
//! — are hoisted once per audio block into `PreparedSynthBlock` instead of being recomputed per
//! sample across every active voice.

/// Default polyphonic voice count for embedded plugin wrappers.
pub const MAX_PLUGIN_VOICES: usize = 8;

/// Minimum supported synthesis sample rate in Hz.
const MIN_SYNTH_SAMPLE_RATE_HZ: f32 = 8_000.0;

/// Two-point `PolyBLEP` band-limited sawtooth oscillator evaluated at normalized `phase` ∈ `[0, 1)`.
#[inline]
#[must_use]
pub fn bandlimited_saw(phase: f32, dt: f32) -> f32 {
    (2.0 * phase - 1.0) - audio_engine::dsp::blep::two_point_bipolar_blep(phase, dt)
}

/// Shared parameter snapshot for [`PluginSynthVoice`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PluginSynthPatch {
    pub cutoff_hz: f32,
    pub resonance: f32,
    pub detune: f32,
    pub drive: f32,
    pub attack_sec: f32,
    pub release_sec: f32,
    pub mix: f32,
    pub gain: f32,
}

impl PluginSynthPatch {
    /// Default patch tuning used by the VST3 plugin wrapper.
    #[must_use]
    pub const fn vst3_default() -> Self {
        Self {
            cutoff_hz: 1_800.0,
            resonance: 0.40,
            detune: 0.22,
            drive: 0.20,
            attack_sec: 0.008,
            release_sec: 0.35,
            mix: 1.0,
            gain: 1.0,
        }
    }

    /// Default patch tuning used by the CLAP plugin wrapper.
    #[must_use]
    pub const fn clap_default() -> Self {
        Self {
            cutoff_hz: 2_200.0,
            resonance: 0.35,
            detune: 0.18,
            drive: 0.20,
            attack_sec: 0.008,
            release_sec: 0.25,
            mix: 1.0,
            gain: 1.0,
        }
    }
}

impl Default for PluginSynthPatch {
    fn default() -> Self {
        Self::vst3_default()
    }
}

/// Precomputed per-block filter, envelope, and drive constants hoisted out of the sample loop.
#[derive(Debug, Clone, Copy)]
pub struct PreparedSynthBlock {
    inv_sr: f32,
    att_step: f32,
    rel_step: f32,
    detune_hi: f32,
    detune_lo: f32,
    drive_amt: f32,
    drv: f32,
    k: f32,
    a1: f32,
    a2: f32,
    a3: f32,
    bright_scale: f32,
    mix: f32,
    dry_mix: f32,
    gain_scale: f32,
}

impl PreparedSynthBlock {
    /// Computes all block-invariant coefficients for `sample_rate` and `patch`.
    #[must_use]
    pub fn new(sample_rate: f32, patch: &PluginSynthPatch) -> Self {
        let sr = sample_rate.max(MIN_SYNTH_SAMPLE_RATE_HZ);
        let inv_sr = 1.0 / sr;
        let att_step = 1.0 / (patch.attack_sec.clamp(0.001, 2.0) * sr);
        let rel_step = 1.0 / (patch.release_sec.clamp(0.01, 4.0) * sr);
        let spread = 0.001 + patch.detune.clamp(0.0, 1.0) * 0.018;
        let drive_amt = patch.drive.clamp(0.0, 1.0);
        let drv = 1.0 + drive_amt * 5.0;
        let fc = patch.cutoff_hz.clamp(40.0, 0.45 * sr);
        let g = (core::f32::consts::PI * fc * inv_sr).tan();
        let k = 2.0 - 1.85 * patch.resonance.clamp(0.0, 0.95);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let bright_scale = ((fc - 2_000.0) / 5_000.0).clamp(0.0, 1.0) * 0.70;
        let mix = patch.mix.clamp(0.0, 1.0);
        Self {
            inv_sr,
            att_step,
            rel_step,
            detune_hi: 1.0 + spread,
            detune_lo: 1.0 - spread * 0.85,
            drive_amt,
            drv,
            k,
            a1,
            a2,
            a3,
            bright_scale,
            mix,
            dry_mix: 1.0 - mix,
            gain_scale: 0.26 * patch.gain.clamp(0.0, 4.0),
        }
    }
}

/// Single stereo supersaw + sub + dual-stage ZDF SVF fallback synth voice.
#[derive(Debug, Clone, Copy, Default)]
pub struct PluginSynthVoice {
    pub active: bool,
    pub releasing: bool,
    pub note: u8,
    freq: f32,
    velocity: f32,
    env: f32,
    phase1: f32,
    phase2: f32,
    phase3: f32,
    sub_phase: f32,
    svf_ic1eq_l: f32,
    svf_ic2eq_l: f32,
    svf_ic1eq_r: f32,
    svf_ic2eq_r: f32,
    svf_ic1eq_b_l: f32,
    svf_ic2eq_b_l: f32,
    svf_ic1eq_b_r: f32,
    svf_ic2eq_b_r: f32,
}

impl PluginSynthVoice {
    /// Starts or retriggers this voice for MIDI `note` with normalized or `0..=127` `velocity`.
    pub fn note_on(&mut self, note: u8, velocity: f32) {
        let norm_vel = if velocity > 1.0 {
            (velocity / 127.0).clamp(0.0, 1.0)
        } else {
            velocity.clamp(0.0, 1.0)
        };
        if norm_vel <= 0.0 {
            self.note_off();
            return;
        }
        self.active = true;
        self.releasing = false;
        self.note = note;
        self.freq = 440.0 * 2.0_f32.powf((f32::from(note) - 69.0) / 12.0);
        self.velocity = norm_vel;
    }

    /// Transitions an active voice into its release envelope stage.
    pub const fn note_off(&mut self) {
        if self.active {
            self.releasing = true;
        }
    }

    /// Advances the voice by one stereo sample using precomputed block coefficients `block`.
    #[inline]
    pub fn next_stereo_sample(&mut self, block: &PreparedSynthBlock) -> (f32, f32) {
        if !self.active {
            return (0.0, 0.0);
        }
        if self.releasing {
            self.env = (self.env - block.rel_step).max(0.0);
            if self.env <= 1e-5 {
                self.active = false;
                self.releasing = false;
                return (0.0, 0.0);
            }
        } else {
            self.env = (self.env + block.att_step).min(0.85);
        }

        let base_inc = self.freq * block.inv_sr;
        let inc1 = base_inc.clamp(0.0, 0.45);
        let inc2 = (base_inc * block.detune_hi).clamp(0.0, 0.45);
        let inc3 = (base_inc * block.detune_lo).clamp(0.0, 0.45);
        let inc_sub = (base_inc * 0.5).clamp(0.0, 0.45);

        self.phase1 = (self.phase1 + inc1).fract();
        self.phase2 = (self.phase2 + inc2).fract();
        self.phase3 = (self.phase3 + inc3).fract();
        self.sub_phase = (self.sub_phase + inc_sub).fract();

        let saw1 = bandlimited_saw(self.phase1, inc1);
        let saw2 = bandlimited_saw(self.phase2, inc2);
        let saw3 = bandlimited_saw(self.phase3, inc3);
        let sub = (self.sub_phase * core::f32::consts::TAU).sin();

        let raw_l = 0.48 * saw1 + 0.36 * saw2 + 0.16 * saw3 + 0.18 * sub;
        let raw_r = 0.16 * saw1 + 0.36 * saw2 + 0.48 * saw3 + 0.18 * sub;

        let scaled_l = raw_l * block.drv;
        let scaled_r = raw_r * block.drv;
        let driven_l = (scaled_l + 0.24 * block.drive_amt * (scaled_l * 3.5).sin()).tanh();
        let driven_r = (scaled_r + 0.24 * block.drive_amt * (scaled_r * 3.5).sin()).tanh();

        let v3_l = driven_l - self.svf_ic2eq_l;
        let v1_l = block.a1 * self.svf_ic1eq_l + block.a2 * v3_l;
        let v2_l = self.svf_ic2eq_l + block.a2 * self.svf_ic1eq_l + block.a3 * v3_l;
        let hp_l = driven_l - block.k * v1_l - v2_l;
        self.svf_ic1eq_l = 2.0 * v1_l - self.svf_ic1eq_l;
        self.svf_ic2eq_l = 2.0 * v2_l - self.svf_ic2eq_l;

        let v3_b_l = v2_l - self.svf_ic2eq_b_l;
        let v1_b_l = block.a1 * self.svf_ic1eq_b_l + block.a2 * v3_b_l;
        let v2_b_l = self.svf_ic2eq_b_l + block.a2 * self.svf_ic1eq_b_l + block.a3 * v3_b_l;
        self.svf_ic1eq_b_l = 2.0 * v1_b_l - self.svf_ic1eq_b_l;
        self.svf_ic2eq_b_l = 2.0 * v2_b_l - self.svf_ic2eq_b_l;

        let v3_r = driven_r - self.svf_ic2eq_r;
        let v1_r = block.a1 * self.svf_ic1eq_r + block.a2 * v3_r;
        let v2_r = self.svf_ic2eq_r + block.a2 * self.svf_ic1eq_r + block.a3 * v3_r;
        let hp_r = driven_r - block.k * v1_r - v2_r;
        self.svf_ic1eq_r = 2.0 * v1_r - self.svf_ic1eq_r;
        self.svf_ic2eq_r = 2.0 * v2_r - self.svf_ic2eq_r;

        let v3_b_r = v2_r - self.svf_ic2eq_b_r;
        let v1_b_r = block.a1 * self.svf_ic1eq_b_r + block.a2 * v3_b_r;
        let v2_b_r = self.svf_ic2eq_b_r + block.a2 * self.svf_ic1eq_b_r + block.a3 * v3_b_r;
        self.svf_ic1eq_b_r = 2.0 * v1_b_r - self.svf_ic1eq_b_r;
        self.svf_ic2eq_b_r = 2.0 * v2_b_r - self.svf_ic2eq_b_r;

        let shaped_l = v2_b_l + block.bright_scale * hp_l;
        let shaped_r = v2_b_r + block.bright_scale * hp_r;
        let amp = self.env * self.velocity * block.gain_scale;
        (
            (raw_l * block.dry_mix + shaped_l * block.mix) * amp,
            (raw_r * block.dry_mix + shaped_r * block.mix) * amp,
        )
    }
}

/// Allocates or steals a voice (preferring releasing voices, then lowest envelope) for `note`.
pub fn note_on_polyphonic(voices: &mut [PluginSynthVoice], note: u8, velocity: f32) {
    if voices.is_empty() {
        return;
    }
    if let Some(slot) = voices.iter_mut().find(|v| v.active && v.note == note) {
        slot.note_on(note, velocity);
        return;
    }
    if let Some(slot) = voices.iter_mut().find(|v| !v.active) {
        slot.note_on(note, velocity);
        return;
    }
    let steal_idx = voices
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            b.releasing
                .cmp(&a.releasing)
                .then_with(|| a.env.total_cmp(&b.env))
        })
        .map_or(0, |(idx, _)| idx);
    voices[steal_idx].note_on(note, velocity);
}

/// Releases every active voice sounding `note`.
pub fn note_off_polyphonic(voices: &mut [PluginSynthVoice], note: u8) {
    for voice in voices {
        if voice.active && voice.note == note {
            voice.note_off();
        }
    }
}

/// Releases every active voice in `voices`.
pub fn note_off_all(voices: &mut [PluginSynthVoice]) {
    for voice in voices {
        if voice.active {
            voice.note_off();
        }
    }
}

/// Renders active fallback voices into interleaved `buf` when the primary graph output is silent.
pub fn render_voices_if_silent(
    voices: &mut [PluginSynthVoice],
    patch: &PluginSynthPatch,
    buf: &mut [f32],
    frames: usize,
    channel_count: usize,
    sample_rate: f32,
) {
    if channel_count == 0
        || frames == 0
        || !voices.iter().any(|v| v.active)
        || !buf.iter().all(|s| s.abs() < 1e-6)
    {
        return;
    }
    let block = PreparedSynthBlock::new(sample_rate, patch);
    for frame in 0..frames {
        let mut sum_l = 0.0_f32;
        let mut sum_r = 0.0_f32;
        for voice in voices.iter_mut() {
            if voice.active {
                let (l, r) = voice.next_stereo_sample(&block);
                sum_l += l;
                sum_r += r;
            }
        }
        let base = frame * channel_count;
        if channel_count >= 2 && base + 1 < buf.len() {
            buf[base] = sum_l;
            buf[base + 1] = sum_r;
        } else if base < buf.len() {
            buf[base] = f32::midpoint(sum_l, sum_r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hoisted_block_coeffs_match_scalar_tangent_math() {
        let patch = PluginSynthPatch::vst3_default();
        let sr = 48_000.0_f32;
        let block = PreparedSynthBlock::new(sr, &patch);
        let expected_g = (core::f32::consts::PI * patch.cutoff_hz / sr).tan();
        let expected_k = 2.0 - 1.85 * patch.resonance;
        let expected_a1 = 1.0 / (1.0 + expected_g * (expected_g + expected_k));
        assert!((block.a1 - expected_a1).abs() < 1e-6);
        assert!((block.a2 - expected_g * expected_a1).abs() < 1e-6);
        assert!((block.a3 - expected_g * expected_g * expected_a1).abs() < 1e-6);
    }

    #[test]
    fn polyphonic_stealing_prefers_releasing_voice() {
        let mut voices = [PluginSynthVoice::default(); MAX_PLUGIN_VOICES];
        let block = PreparedSynthBlock::new(48_000.0, &PluginSynthPatch::vst3_default());
        for idx in 0..MAX_PLUGIN_VOICES {
            note_on_polyphonic(&mut voices, 48 + idx as u8, 0.9);
        }
        for _ in 0..128 {
            for v in &mut voices {
                let (l, r) = v.next_stereo_sample(&block);
                assert!(l.is_finite() && r.is_finite());
            }
        }
        note_off_polyphonic(&mut voices, 53);
        assert!(voices[5].releasing);
        note_on_polyphonic(&mut voices, 96, 0.8);
        assert_eq!(voices[5].note, 96);
        assert!(!voices[5].releasing);
    }
}
