//! Extended acoustic material profiles and 8-voice polyphonic modal resonator bank.

use alloc::vec::Vec;

use super::{
    BIPOLAR_NOISE_SCALE, DAMPING_DECAY_SCALE_S, EXCITATION_DURATION_S, MALLET_CONTACT_DURATION_S,
    MALLET_PULSE_GAIN, MAX_MODES, MIN_EXCITATION_SAMPLES, MIN_MODE_DECAY_S,
    MODAL_EXCITATION_REFERENCE_DECAY_S, MODAL_NYQUIST_GUARD_RATIO, Material, ModeCoefficients,
    REFERENCE_SAMPLE_RATE, STRIKE_COMMON_NOISE_GAIN, STRIKE_SIDE_NOISE_GAIN, STRIKE_VELOCITY_SCALE,
};
use crate::fast_math::FastMathExt;

/// Number of supplemental polyphonic stereo modal voices (plus primary voice = 8 total).
#[cfg(any(target_os = "none", all(feature = "embedded-dsp", not(test))))]
pub(super) const MAX_POLY_MODAL_VOICES: usize = 1;
/// Number of supplemental polyphonic stereo modal voices (plus primary voice = 8 total).
#[cfg(not(any(target_os = "none", all(feature = "embedded-dsp", not(test)))))]
pub(super) const MAX_POLY_MODAL_VOICES: usize = 7;

/// Maximum valid numeric `material` selector (`0..=7`).
pub(super) const MAX_MATERIAL_VALUE: f32 = 7.0;
/// Threshold below which a decaying polyphonic modal voice returns to idle.
pub(super) const MODAL_SILENCE_EPS: f64 = 1.0e-7;
/// Minimum blocks a freshly struck polyphonic voice remains active before energy gating.
const STRIKE_HOLD_SAMPLES: usize = 512;
/// Velocity-to-upper-mode mallet hardness exponent (`1.0` at full velocity, warmer on soft hits).
const VEL_HARDNESS_MAX_EXP: f32 = 5.80;
/// Felt damper release `T60` in seconds for pedal/bar-damped materials (`TonaBar`).
const VIBE_DAMPER_T60_S: f64 = 0.42;
/// Gentle hand/muffle release `T60` in seconds for orchestral `TimpaniHead`.
const TIMPANI_RELEASE_T60_S: f64 = 0.92;
/// Fast smooth crossfade damp `T60` in seconds when stealing an active modal voice.
const STEAL_FADE_SECS: f32 = 0.004;
const STEAL_PER_SAMPLE_DAMP_REF: f64 = 0.94;
const LN_T60: f64 = -6.907_755_278_982_137;
/// Subtle stereo pitch pan span keeping polyphonic mallets spacious and mono-compatible.
const MODAL_POLY_PAN_SPAN: f32 = 0.18;
/// Reference fundamental (`C4`, Hz) and clamp bounds for acoustic radiation-velocity keytracking
/// (offsets the discrete resonator's `1/sin(w)` displacement growth in the bass register while
/// preserving crisp upper-octave projection).
const RADIATION_REF_FREQ_HZ: f32 = 261.625_58;
const MIN_RADIATION_FREQ_RATIO: f32 = 0.18;
const MAX_RADIATION_FREQ_RATIO: f32 = 4.0;
const BAR_BELL_RADIATION_EXP: f32 = 0.55;
const TIMPANI_RADIATION_EXP: f32 = 1.10;
/// Headroom-calibrated yarn-mallet contact parameters for `MarimbaBar` (`< 0 dBFS` @ `gain=1`).
const MARIMBA_CONTACT_S: f32 = 0.000_24;
const MARIMBA_PULSE_GAIN: f32 = 0.240;
const MARIMBA_COMMON_NOISE: f32 = 0.0;
const MARIMBA_SIDE_NOISE: f32 = 0.0;
const MARIMBA_RELEASE_T60_S: f64 = 0.36;
/// Headroom-calibrated cord-mallet contact parameters for `TonaBar` (`< 0 dBFS` @ `gain=1`).
const VIBE_CONTACT_S: f32 = 0.000_26;
const VIBE_PULSE_GAIN: f32 = 0.235;
const VIBE_COMMON_NOISE: f32 = 0.0;
const VIBE_SIDE_NOISE: f32 = 0.0;
/// Headroom-calibrated bronze clapper contact parameters for `BronzeBell` (`< 0 dBFS` @ `gain=1`).
const BRONZE_CONTACT_S: f32 = 0.000_22;
const BRONZE_PULSE_GAIN: f32 = 0.280;
const BRONZE_COMMON_NOISE: f32 = 0.0;
const BRONZE_SIDE_NOISE: f32 = 0.0;
/// Headroom-calibrated felt-mallet contact parameters for `TimpaniHead` (`< 0 dBFS` @ `gain=1`).
const TIMPANI_CONTACT_S: f32 = 0.000_72;
const TIMPANI_PULSE_GAIN: f32 = 0.065;
const TIMPANI_COMMON_NOISE: f32 = 0.0;
const TIMPANI_SIDE_NOISE: f32 = 0.0;

/// Physical mallet contact profile for a given [`Material`].
#[derive(Debug, Clone, Copy)]
pub(super) struct MalletStrikeProfile {
    pub contact_dur_s: f32,
    pub pulse_gain: f32,
    pub common_noise: f32,
    pub side_noise: f32,
    pub radiation_exp: f32,
    pub release_t60_s: Option<f64>,
}

/// Returns the physical mallet strike parameters for `mat` (preserving exact legacy profiles
/// for `Metal`, `Wood`, `Glass`, and `Membrane`).
#[must_use]
pub(super) const fn mallet_profile(mat: Material) -> MalletStrikeProfile {
    match mat {
        Material::Metal | Material::Wood | Material::Glass | Material::Membrane => {
            MalletStrikeProfile {
                contact_dur_s: MALLET_CONTACT_DURATION_S,
                pulse_gain: MALLET_PULSE_GAIN,
                common_noise: STRIKE_COMMON_NOISE_GAIN,
                side_noise: STRIKE_SIDE_NOISE_GAIN,
                radiation_exp: 0.0,
                release_t60_s: None,
            }
        }
        Material::MarimbaBar => MalletStrikeProfile {
            contact_dur_s: MARIMBA_CONTACT_S,
            pulse_gain: MARIMBA_PULSE_GAIN,
            common_noise: MARIMBA_COMMON_NOISE,
            side_noise: MARIMBA_SIDE_NOISE,
            radiation_exp: BAR_BELL_RADIATION_EXP,
            release_t60_s: Some(MARIMBA_RELEASE_T60_S),
        },
        Material::TonaBar => MalletStrikeProfile {
            contact_dur_s: VIBE_CONTACT_S,
            pulse_gain: VIBE_PULSE_GAIN,
            common_noise: VIBE_COMMON_NOISE,
            side_noise: VIBE_SIDE_NOISE,
            radiation_exp: BAR_BELL_RADIATION_EXP,
            release_t60_s: Some(VIBE_DAMPER_T60_S),
        },
        Material::BronzeBell => MalletStrikeProfile {
            contact_dur_s: BRONZE_CONTACT_S,
            pulse_gain: BRONZE_PULSE_GAIN,
            common_noise: BRONZE_COMMON_NOISE,
            side_noise: BRONZE_SIDE_NOISE,
            radiation_exp: BAR_BELL_RADIATION_EXP,
            release_t60_s: None,
        },
        Material::TimpaniHead => MalletStrikeProfile {
            contact_dur_s: TIMPANI_CONTACT_S,
            pulse_gain: TIMPANI_PULSE_GAIN,
            common_noise: TIMPANI_COMMON_NOISE,
            side_noise: TIMPANI_SIDE_NOISE,
            radiation_exp: TIMPANI_RADIATION_EXP,
            release_t60_s: Some(TIMPANI_RELEASE_T60_S),
        },
    }
}

/// Concert arch-undercut rosewood marimba + closed Helmholtz resonator tube mode tables.
#[must_use]
pub(super) const fn marimba_bar_tables() -> ([f32; MAX_MODES], [f32; MAX_MODES], [f32; MAX_MODES]) {
    let ratios = [
        1.000, 2.000, 3.000, 3.500, 4.000, 5.000, 6.000, 9.880, 12.00, 14.00, 16.00, 18.00, 20.00,
        22.00, 24.00, 26.00, 28.00, 30.00, 32.00, 34.00, 36.00, 38.00, 40.00, 42.00,
    ];
    let amps = [
        0.58, 0.08, 0.04, 0.0, 1.72, 0.0, 0.0, 2.10, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
    ];
    let decays = [
        0.200, 0.090, 0.060, 0.010, 0.105, 0.010, 0.010, 0.045, 0.010, 0.010, 0.010, 0.010, 0.010,
        0.010, 0.010, 0.010, 0.010, 0.010, 0.010, 0.010, 0.010, 0.010, 0.010, 0.010,
    ];
    (ratios, amps, decays)
}

/// Concert arch-undercut aluminum vibraphone + resonator tube mode tables.
#[must_use]
pub(super) const fn tona_bar_tables() -> ([f32; MAX_MODES], [f32; MAX_MODES], [f32; MAX_MODES]) {
    let ratios = [
        1.000, 2.000, 3.000, 3.500, 4.000, 5.000, 6.000, 10.00, 12.00, 14.00, 16.00, 18.00, 20.00,
        22.00, 24.00, 26.00, 28.00, 30.00, 32.00, 34.00, 36.00, 38.00, 40.00, 42.00,
    ];
    let amps = [
        0.64, 0.08, 0.03, 0.0, 1.55, 0.0, 0.0, 1.50, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
    ];
    let decays = [
        0.520, 0.240, 0.140, 0.010, 0.300, 0.010, 0.010, 0.075, 0.010, 0.010, 0.010, 0.010, 0.010,
        0.010, 0.010, 0.010, 0.010, 0.010, 0.010, 0.010, 0.010, 0.010, 0.010, 0.010,
    ];
    (ratios, amps, decays)
}

/// 5-point-tuned cast bronze church/orchestral bell with pure luminous harmonic chime.
#[must_use]
pub(super) const fn bronze_bell_tables() -> ([f32; MAX_MODES], [f32; MAX_MODES], [f32; MAX_MODES]) {
    let ratios = [
        0.500, 1.000, 1.1892, 1.4983, 2.000, 3.000, 4.000, 5.000, 6.000, 8.000, 10.00, 12.00,
        14.00, 16.00, 18.00, 20.00, 22.00, 24.00, 26.00, 28.00, 30.00, 32.00, 34.00, 36.00,
    ];
    let amps = [
        0.10, 0.34, 0.28, 0.30, 1.15, 1.65, 1.95, 1.45, 1.10, 0.55, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
    ];
    let decays = [
        0.52, 0.48, 0.38, 0.35, 0.44, 0.32, 0.25, 0.16, 0.12, 0.07, 0.01, 0.01, 0.01, 0.01, 0.01,
        0.01, 0.01, 0.01, 0.01, 0.01, 0.01, 0.01, 0.01, 0.01,
    ];
    (ratios, amps, decays)
}

/// Air-loaded parabolic copper-bowl concert timpani (Rossing 1982: `1 : 1.50 : 2.00 : 2.44 : 2.89`).
#[must_use]
pub(super) const fn timpani_head_tables() -> ([f32; MAX_MODES], [f32; MAX_MODES], [f32; MAX_MODES])
{
    let ratios = [
        0.842, 1.000, 1.501, 1.998, 2.442, 2.894, 3.345, 4.000, 4.500, 5.000, 5.500, 6.000, 6.500,
        7.000, 7.500, 8.000, 8.500, 9.000, 9.500, 10.00, 10.50, 11.00, 11.50, 12.00,
    ];
    let amps = [
        0.07, 0.48, 0.88, 0.94, 0.76, 0.52, 0.24, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
    ];
    let decays = [
        0.045, 0.24, 0.26, 0.24, 0.18, 0.13, 0.07, 0.01, 0.01, 0.01, 0.01, 0.01, 0.01, 0.01, 0.01,
        0.01, 0.01, 0.01, 0.01, 0.01, 0.01, 0.01, 0.01, 0.01,
    ];
    (ratios, amps, decays)
}

/// Computes `f64` sample-rate-invariant resonator coefficients with velocity-to-hardness shading.
#[must_use]
pub(super) fn build_mode_coeffs(
    (ratios, amps, decays): (&[f32; MAX_MODES], &[f32; MAX_MODES], &[f32; MAX_MODES]),
    (freq, damping, brightness, velocity): (f32, f32, f32, f32),
    (num_modes, sample_rate, released, profile): (usize, f32, bool, MalletStrikeProfile),
) -> [ModeCoefficients; MAX_MODES] {
    let mut coeffs = [ModeCoefficients::default(); MAX_MODES];
    if num_modes == 0 || !freq.is_finite() || freq <= 0.0 {
        return coeffs;
    }
    let sr_f64 = f64::from(sample_rate.max(1.0));
    let r_ref = libm::exp(-1.0 / (MODAL_EXCITATION_REFERENCE_DECAY_S * REFERENCE_SAMPLE_RATE));
    let ref_gain = libm::sqrt((1.0 - r_ref * r_ref).max(0.0));
    let sr_scale = REFERENCE_SAMPLE_RATE / sr_f64;
    let rad_scale = if profile.radiation_exp > 0.0 {
        f64::from(libm::powf(
            (freq / RADIATION_REF_FREQ_HZ)
                .clamp(MIN_RADIATION_FREQ_RATIO, MAX_RADIATION_FREQ_RATIO),
            profile.radiation_exp,
        ))
    } else {
        1.0
    };
    let exc_gain = ref_gain * sr_scale * sr_scale * rad_scale;

    let inv_num = 1.0 / (num_modes as f32);
    let nyquist_mute = sample_rate * MODAL_NYQUIST_GUARD_RATIO;
    let damp_scaled = damping * DAMPING_DECAY_SCALE_S;
    let inv_bright_lin = 1.0 - brightness.clamp(0.0, 1.0);
    let inv_bright = inv_bright_lin * inv_bright_lin;
    let vel_clamped = velocity.clamp(0.05, 1.0);
    let rel_damp = match (released, profile.release_t60_s) {
        (true, Some(t60)) => libm::exp(LN_T60 / (t60 * sr_f64)),
        _ => 1.0,
    };

    for (mi, coeff) in coeffs.iter_mut().enumerate().take(num_modes) {
        let mode_freq = freq * ratios[mi];
        if mode_freq <= 0.0 || mode_freq >= nyquist_mute {
            continue;
        }
        let w = core::f64::consts::TAU * f64::from(mode_freq) / sr_f64;
        let mode_frac = (mi as f32) * inv_num;
        let bright_atten = 1.0 - ((mi + 1) as f32 * inv_num) * inv_bright;
        let vel_shade = if mi == 0 || (vel_clamped - 1.0).abs() < 1.0e-5 {
            1.0
        } else {
            libm::powf(vel_clamped, VEL_HARDNESS_MAX_EXP * mode_frac)
        };
        let decay_time = (damp_scaled * decays[mi] * bright_atten).max(MIN_MODE_DECAY_S);
        let r = libm::exp(-1.0 / (f64::from(decay_time) * sr_f64)) * rel_damp;
        *coeff = ModeCoefficients {
            drive: f64::from(amps[mi] * vel_shade) * exc_gain,
            c1: 2.0 * r * libm::cos(w),
            c2: r * r,
        };
    }
    coeffs
}

/// Evaluates one sample of SR-invariant mallet impulse + interpolated contact noise.
#[inline]
pub(super) fn advance_mallet_strike(
    exc_rem: &mut usize,
    strike_idx: &mut usize,
    noise_phase: &mut f32,
    noise_prev: &mut (f32, f32),
    noise_next: &mut (f32, f32),
    rng: &mut fast_rands::StdRand,
    (profile, sample_rate): (MalletStrikeProfile, f32),
) -> (bool, f32, f32) {
    use fast_rands::Rand;
    if *exc_rem == 0 {
        return (false, 0.0, 0.0);
    }
    let contact_samples = (sample_rate * profile.contact_dur_s).max(1.0);
    let t_pos = (*strike_idx as f32) + 0.5;
    let pulse = if t_pos < contact_samples {
        profile.pulse_gain
            * crate::fast_math::fast_sin(core::f32::consts::PI * t_pos / contact_samples)
    } else {
        0.0
    };
    let mut phase = *noise_phase;
    let whole_steps = if phase >= 1.0 { phase as usize } else { 0 };
    for _ in 0..whole_steps {
        *noise_prev = *noise_next;
        let cn = ((rng.next() >> 40) as u32 as f32) * BIPOLAR_NOISE_SCALE - 1.0;
        let sn = ((rng.next() >> 40) as u32 as f32) * BIPOLAR_NOISE_SCALE - 1.0;
        *noise_next = (cn, sn);
        phase -= 1.0;
    }
    let c_noise = noise_prev.0 + phase * (noise_next.0 - noise_prev.0);
    let s_noise = noise_prev.1 + phase * (noise_next.1 - noise_prev.1);
    *noise_phase = phase + (REFERENCE_SAMPLE_RATE as f32) / sample_rate.max(1.0);
    *exc_rem = exc_rem.saturating_sub(1);
    *strike_idx += 1;
    (
        true,
        pulse + profile.common_noise * c_noise,
        profile.side_noise * s_noise,
    )
}

/// Independent stereo polyphonic modal voice with 24 `f64` 2nd-order resonators per channel.
#[derive(Debug, Clone)]
pub(super) struct ModalPolyVoice {
    pub active: bool,
    pub released: bool,
    pub note: u8,
    pub midi_channel: u8,
    pub freq: f32,
    pub velocity: f32,
    pub age: u64,
    pub onset_delay: usize,
    pub excitation_samples: usize,
    pub strike_sample_idx: usize,
    pub hold_samples: usize,
    pub steal_rem: usize,
    pub last_peak: f64,
    pub noise_phase: f32,
    pub noise_prev: (f32, f32),
    pub noise_next: (f32, f32),
    pub pan_gains: [f32; 2],
    pub y1: [[f64; MAX_MODES]; 2],
    pub y2: [[f64; MAX_MODES]; 2],
}

impl Default for ModalPolyVoice {
    fn default() -> Self {
        Self {
            active: false,
            released: false,
            note: 60,
            midi_channel: 0,
            freq: crate::constants::DEFAULT_REFERENCE_FREQUENCY,
            velocity: 1.0,
            age: 0,
            onset_delay: 0,
            excitation_samples: 0,
            strike_sample_idx: 0,
            hold_samples: 0,
            steal_rem: 0,
            last_peak: 0.0,
            noise_phase: 1.0,
            noise_prev: (0.0, 0.0),
            noise_next: (0.0, 0.0),
            pan_gains: [1.0, 1.0],
            y1: [[0.0; MAX_MODES]; 2],
            y2: [[0.0; MAX_MODES]; 2],
        }
    }
}

impl ModalPolyVoice {
    pub(super) const fn clear(&mut self) {
        self.active = false;
        self.released = false;
        self.onset_delay = 0;
        self.excitation_samples = 0;
        self.strike_sample_idx = 0;
        self.hold_samples = 0;
        self.steal_rem = 0;
        self.last_peak = 0.0;
        self.y1 = [[0.0; MAX_MODES]; 2];
        self.y2 = [[0.0; MAX_MODES]; 2];
    }

    pub(super) fn trigger(
        &mut self,
        (note, midi_channel, freq, velocity): (u8, u8, f32, f32),
        (onset_delay, age, sample_rate, was_ringing): (usize, u64, f32, bool),
        rng: &mut fast_rands::StdRand,
    ) {
        use fast_rands::Rand;
        if was_ringing && (self.note != note || self.midi_channel != midi_channel) {
            self.steal_rem = ((sample_rate * STEAL_FADE_SECS).fast_round() as usize).max(12);
        } else if !was_ringing {
            self.y1 = [[0.0; MAX_MODES]; 2];
            self.y2 = [[0.0; MAX_MODES]; 2];
            self.steal_rem = 0;
        }
        let c0 = ((rng.next() >> 40) as u32 as f32) * BIPOLAR_NOISE_SCALE - 1.0;
        let s0 = ((rng.next() >> 40) as u32 as f32) * BIPOLAR_NOISE_SCALE - 1.0;
        let c1 = ((rng.next() >> 40) as u32 as f32) * BIPOLAR_NOISE_SCALE - 1.0;
        let s1 = ((rng.next() >> 40) as u32 as f32) * BIPOLAR_NOISE_SCALE - 1.0;
        let pan = ((f32::from(note) - 60.0) / 30.0).clamp(-1.0, 1.0) * MODAL_POLY_PAN_SPAN;
        let angle = (pan + 1.0) * core::f32::consts::FRAC_PI_4;
        let norm = core::f32::consts::SQRT_2;
        self.pan_gains = [libm::cosf(angle) * norm, libm::sinf(angle) * norm];
        self.active = true;
        self.released = false;
        self.note = note;
        self.midi_channel = midi_channel;
        self.freq = freq;
        self.velocity = velocity;
        self.age = age;
        self.onset_delay = onset_delay;
        self.excitation_samples =
            (sample_rate * EXCITATION_DURATION_S).max(MIN_EXCITATION_SAMPLES) as usize;
        self.strike_sample_idx = 0;
        self.hold_samples = STRIKE_HOLD_SAMPLES;
        self.last_peak = f64::from(velocity);
        self.noise_prev = (c0, s0);
        self.noise_next = (c1, s1);
        self.noise_phase = 0.0;
    }

    pub(super) fn render_add(
        &mut self,
        wet_acc: &mut [f32],
        frames: usize,
        chan_count: usize,
        active_coeffs: &[ModeCoefficients],
        (profile, sample_rate): (MalletStrikeProfile, f32),
        rng: &mut fast_rands::StdRand,
    ) {
        let active_ch = chan_count.min(2);
        let steal_damp = if self.steal_rem > 0 {
            libm::pow(
                STEAL_PER_SAMPLE_DAMP_REF,
                REFERENCE_SAMPLE_RATE / f64::from(sample_rate.max(1.0)),
            )
        } else {
            1.0
        };
        let mut peak = 0.0_f64;
        for i in 0..frames {
            let do_damp = if self.steal_rem > 0 {
                self.steal_rem -= 1;
                true
            } else {
                false
            };
            let (exciting, common, side) = if i >= self.onset_delay {
                advance_mallet_strike(
                    &mut self.excitation_samples,
                    &mut self.strike_sample_idx,
                    &mut self.noise_phase,
                    &mut self.noise_prev,
                    &mut self.noise_next,
                    rng,
                    (profile, sample_rate),
                )
            } else {
                (false, 0.0, 0.0)
            };
            for ch in 0..active_ch {
                let x = if exciting {
                    let sign = if ch == 0 { -1.0 } else { 1.0 };
                    f64::from((common + sign * side) * STRIKE_VELOCITY_SCALE * self.velocity)
                } else {
                    0.0
                };
                let mut sum = 0.0_f64;
                for (mi, &c) in active_coeffs.iter().enumerate() {
                    if do_damp {
                        self.y1[ch][mi] *= steal_damp;
                        self.y2[ch][mi] *= steal_damp;
                    }
                    let y = c.drive * x + c.c1 * self.y1[ch][mi] - c.c2 * self.y2[ch][mi];
                    if y.is_finite() {
                        self.y2[ch][mi] = self.y1[ch][mi];
                        self.y1[ch][mi] = y;
                        sum += y;
                    } else {
                        self.y1[ch][mi] = 0.0;
                        self.y2[ch][mi] = 0.0;
                    }
                }
                peak = peak.max(sum.abs());
                wet_acc[i * chan_count + ch] += (sum as f32) * self.pan_gains[ch];
            }
        }
        self.onset_delay = self.onset_delay.saturating_sub(frames);
        self.last_peak = peak;
        if self.excitation_samples > 0 || peak > MODAL_SILENCE_EPS {
            self.hold_samples = STRIKE_HOLD_SAMPLES;
        } else {
            self.hold_samples = self.hold_samples.saturating_sub(frames);
            if self.hold_samples == 0 {
                self.clear();
            }
        }
    }
}

/// Selects the optimal polyphonic voice slot for a new `NoteOn` with zero heap allocation.
#[must_use]
pub(super) fn select_modal_poly_slot(voices: &[ModalPolyVoice], note: u8, channel: u8) -> usize {
    if let Some(idx) = voices
        .iter()
        .position(|v| v.active && v.note == note && v.midi_channel == channel)
    {
        return idx;
    }
    if let Some(idx) = voices.iter().position(|v| !v.active) {
        return idx;
    }
    voices
        .iter()
        .enumerate()
        .filter(|(_, v)| v.released)
        .min_by(|(_, a), (_, b)| {
            a.last_peak
                .total_cmp(&b.last_peak)
                .then_with(|| a.age.cmp(&b.age))
        })
        .or_else(|| {
            voices
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| a.last_peak.total_cmp(&b.last_peak))
        })
        .map_or(0, |(idx, _)| idx)
}

/// Pre-allocates the supplemental polyphonic modal voice bank.
#[must_use]
pub(super) fn alloc_modal_poly_voices() -> Vec<ModalPolyVoice> {
    let mut out = Vec::new();
    out.reserve_exact(MAX_POLY_MODAL_VOICES);
    for _ in 0..MAX_POLY_MODAL_VOICES {
        out.push(ModalPolyVoice::default());
    }
    out
}
