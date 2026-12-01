use super::{
    NOISE_PSD_REF_SAMPLE_RATE, apply_drum_tone_tilt, clamp_sample_rate, one_pole_lp_coeff,
    soft_clip_cubic, white_noise_psd_scale,
};
use crate::{
    data_model::Waveform,
    dsp::{
        biquad::{BiquadCoeffs, Df2tBiquadState},
        envelope::LiteEnvelope,
        noise::LiteNoise,
        oscillator::LiteOscillator,
    },
    fast_math::FastMathExt,
};

const CYMBAL_OSC_COUNT: usize = 6;
const CYMBAL_INIT_PHASE_STEP: f32 = 0.137;
const CYMBAL_SHIMMER_HP_CUTOFF_HZ: f32 = 4_600.0;
const CYMBAL_BANDLIMIT_CUTOFF_HZ: f32 = 14_600.0;
const CYMBAL_NYQUIST_CEIL_FRAC: f32 = 0.46;
const CYMBAL_TONE_TILT_HZ: f32 = 1_800.0;
const FILTER_UPDATE_TOL_HZ: f32 = 0.01;
const NEUTRAL_TONE: f32 = 0.5;
const TONE_BYPASS_EPS: f32 = 1.0e-6;

// --- Crash constants ---
const CRASH_MIN_PITCH: f32 = 0.1;
const CRASH_MIN_DECAY: f32 = 0.02;
const CRASH_ATTACK_SEC: f32 = 0.002;
const CRASH_MODE_FREQS: [f32; CYMBAL_OSC_COUNT] = [312.0, 458.0, 742.0, 1_185.0, 1_960.0, 3_190.0];
const CRASH_SUM_OSC_MIX: f32 = 0.085;
const CRASH_RM_OSC_MIX: f32 = 0.135;
const CRASH_NOISE_MIX: f32 = 0.78;
const CRASH_STICK_SNAP: f32 = 0.18;
const CRASH_FILTER_BASE_FREQ: f32 = 2_050.0;
const CRASH_FILTER_MIN_HZ: f32 = 1_100.0;
const CRASH_FILTER_MAX_HZ: f32 = 4_400.0;
const CRASH_FILTER_Q: f32 = 0.58;
const CRASH_SHIMMER_GAIN: f32 = 0.52;
const CRASH_SAT_DRIVE: f32 = 1.65;
const CRASH_OUTPUT_GAIN: f32 = 0.62;

// --- Ride constants ---
const RIDE_MIN_PITCH: f32 = 0.1;
const RIDE_MIN_DECAY: f32 = 0.02;
const RIDE_ATTACK_SEC: f32 = 0.001;
const RIDE_MODE_FREQS: [f32; CYMBAL_OSC_COUNT] = [528.0, 754.0, 1_198.0, 1_892.0, 2_985.0, 4_510.0];
const RIDE_SUM_OSC_MIX: f32 = 0.095;
const RIDE_RM_OSC_MIX: f32 = 0.125;
const RIDE_NOISE_MIX: f32 = 0.42;
const RIDE_STICK_SNAP: f32 = 0.20;
const RIDE_FILTER_BASE_FREQ: f32 = 2_350.0;
const RIDE_FILTER_MIN_HZ: f32 = 1_300.0;
const RIDE_FILTER_MAX_HZ: f32 = 4_800.0;
const RIDE_FILTER_Q: f32 = 0.65;
const RIDE_SHIMMER_GAIN: f32 = 0.48;
const RIDE_SAT_DRIVE: f32 = 1.60;
const RIDE_OUTPUT_GAIN: f32 = 0.66;
const RIDE_DECAY_BASE: f32 = 0.90;

// --- Cowbell / Rim / Wood Clave constants ---
const COWBELL_MIN_PITCH: f32 = 0.1;
const COWBELL_PITCH_SCALE: f32 = 2.0;
const COWBELL_TONE_SPAN: f32 = 2.0;
const COWBELL_ATTACK_SEC: f32 = 0.0008;
const COWBELL_OSC1_FREQ: f32 = 540.0;
const COWBELL_OSC2_FREQ: f32 = 800.0;
/// High rosewood clave / rim resonance (`1875 Hz * 1.28 = 2400 Hz` at `pitch = 0.64`).
const COWBELL_CLAVE_FREQ: f32 = 1_875.0;
const COWBELL_FILTER_BASE_FREQ: f32 = 1_160.0;
const COWBELL_FILTER_MIN_HZ: f32 = 420.0;
const COWBELL_FILTER_MAX_HZ: f32 = 6_800.0;
const COWBELL_SQUARE_DRIVE: f32 = 1.45;
const COWBELL_OSC1_FUND_MIX: f32 = 0.66;
const COWBELL_OSC1_SQUARE_MIX: f32 = 0.34;
const COWBELL_OSC2_FUND_MIX: f32 = 0.58;
const COWBELL_OSC2_SQUARE_MIX: f32 = 0.42;
const COWBELL_AIR_SHEEN_BLEND: f32 = 0.18;
/// `final_pitch` knee above which `brightness: Xkhz` engages bright metallic cowbell/agogo overtones
/// while keeping `pitch = 0.5` (`final_pitch = 1.0`) and `RIM_PITCH = 0.64` (`final_pitch = 1.28`) untouched.
const COWBELL_BRIGHT_PITCH_KNEE: f32 = 1.35;
const COWBELL_BRIGHT_PITCH_SPAN: f32 = 1.65;
const COWBELL_DECAY_KNEE: f32 = 0.09;
const COWBELL_MIN_DECAY_SEC: f32 = 0.018;
const COWBELL_KNEE_DECAY_SEC: f32 = 0.180;
const COWBELL_LONG_SLOPE_SEC: f32 = 0.1463;
const COWBELL_STRIKE_BEND_DEPTH: f32 = 0.16;
const COWBELL_CLICK_DECAY_RATE: f32 = -245.0;
const COWBELL_CLICK_HP_HZ: f32 = 1_900.0;
const COWBELL_CLICK_LP_HZ: f32 = 6_200.0;
const COWBELL_OSC1_BASE_W: f32 = 0.72;
const COWBELL_OSC1_TILT_SLOPE: f32 = 0.36;
const COWBELL_OSC1_MIN_W: f32 = 0.22;
const COWBELL_OSC1_MAX_W: f32 = 1.05;
const COWBELL_OSC2_BASE_W: f32 = 0.36;
const COWBELL_OSC2_TILT_SLOPE: f32 = 0.46;
const COWBELL_OSC2_MIN_W: f32 = 0.04;
const COWBELL_OSC2_MAX_W: f32 = 0.90;
const COWBELL_RM_BASE_W: f32 = 0.12;
const COWBELL_RM_BRIGHT_SLOPE: f32 = 0.28;
const COWBELL_RM_DARK_SLOPE: f32 = 0.10;
const COWBELL_CLAVE_BODY_BASE_W: f32 = 0.10;
const COWBELL_CLAVE_BODY_BRIGHT_SLOPE: f32 = 0.36;
const COWBELL_CLAVE_DIRECT_SLOPE: f32 = 1.28;
const COWBELL_RIM_CLICK_SLOPE: f32 = 0.72;
const COWBELL_BODY_TILT_ATTEN: f32 = 0.46;
const COWBELL_BODY_TILT_MIN: f32 = 0.40;
const COWBELL_METALLIC_CLIP_DRIVE: f32 = 2.6;
const COWBELL_METALLIC_EDGE_SLOPE: f32 = 0.36;
const COWBELL_SNAP_BASE: f32 = 0.20;
const COWBELL_SNAP_TILT_SLOPE: f32 = 0.12;
const COWBELL_SNAP_MIN: f32 = 0.06;
const COWBELL_FREQ_BRIGHT_SLOPE: f32 = 1.15;
const COWBELL_FREQ_DARK_SLOPE: f32 = 0.34;
const COWBELL_BASE_Q: f32 = 1.15;
const COWBELL_BRIGHT_Q_DROP: f32 = 0.35;
const COWBELL_SAT_DRIVE: f32 = 1.32;
const COWBELL_OUTPUT_GAIN: f32 = 0.62;
const COWBELL_TONE_TILT_HZ: f32 = 950.0;

#[inline]
#[must_use]
fn cymbal_bandlimit_hz(sample_rate: f32) -> f32 {
    CYMBAL_BANDLIMIT_CUTOFF_HZ.min((sample_rate * CYMBAL_NYQUIST_CEIL_FRAC).max(3_200.0))
}

#[inline]
#[must_use]
fn compute_cowbell_decay_sec(decay: f32) -> f32 {
    let d = decay.clamp(0.0, 1.0);
    if d <= COWBELL_DECAY_KNEE {
        (d * 2.0).max(COWBELL_MIN_DECAY_SEC)
    } else {
        COWBELL_KNEE_DECAY_SEC + (d - COWBELL_DECAY_KNEE) * COWBELL_LONG_SLOPE_SEC
    }
}

#[derive(Debug, Clone)]
pub struct CrashSynth {
    pub sample_rate: f32,
    pub sample_rate_inv: f32,
    pub noise: LiteNoise,
    pub oscs: [LiteOscillator; CYMBAL_OSC_COUNT],
    pub amp_env: LiteEnvelope,
    pub filter: Df2tBiquadState,
    cached_coeffs: BiquadCoeffs,
    last_filter_freq: f32,
    last_decay_mult: f32,
    shimmer_hp_lp_state: f32,
    shimmer_hp_coeff: f32,
    lp_state: f32,
    lp2_state: f32,
    lp_coeff: f32,
    tone_lp: f32,
    noise_sr_scale: f32,
}

impl CrashSynth {
    #[inline]
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sample_rate = clamp_sample_rate(sample_rate);
        let top_hz = cymbal_bandlimit_hz(sample_rate);
        Self {
            sample_rate,
            sample_rate_inv: 1.0 / sample_rate,
            noise: LiteNoise::default(),
            oscs: core::array::from_fn(|i| LiteOscillator {
                phase: crate::fast_math::ext::MissingFloatExt::fract(
                    i as f32 * CYMBAL_INIT_PHASE_STEP,
                ),
                ..Default::default()
            }),
            amp_env: LiteEnvelope::default(),
            filter: Df2tBiquadState::new(),
            cached_coeffs: BiquadCoeffs::default(),
            last_filter_freq: -1.0,
            last_decay_mult: -1.0,
            shimmer_hp_lp_state: 0.0,
            shimmer_hp_coeff: one_pole_lp_coeff(CYMBAL_SHIMMER_HP_CUTOFF_HZ, sample_rate),
            lp_state: 0.0,
            lp2_state: 0.0,
            lp_coeff: one_pole_lp_coeff(top_hz, sample_rate),
            tone_lp: 0.0,
            noise_sr_scale: white_noise_psd_scale(sample_rate),
        }
    }

    #[inline]
    pub const fn trigger(&mut self) {
        self.amp_env.trigger();
        self.tone_lp = 0.0;
    }

    #[inline]
    pub fn process_with_tone(
        &mut self,
        pitch: f32,
        decay: f32,
        master: f32,
        fine: f32,
        tone: f32,
    ) -> f32 {
        let raw = self.process(pitch, decay, master, fine);
        apply_drum_tone_tilt(
            raw,
            tone,
            self.sample_rate,
            CYMBAL_TONE_TILT_HZ,
            &mut self.tone_lp,
        )
    }

    #[inline]
    pub fn process(&mut self, pitch: f32, decay: f32, master: f32, fine: f32) -> f32 {
        let final_pitch = (pitch * 2.0 * master * fine).max(CRASH_MIN_PITCH);
        let decay_mult = (decay * 2.0).max(CRASH_MIN_DECAY);

        if (decay_mult - self.last_decay_mult).abs() > f32::EPSILON {
            self.amp_env.set_params(
                CRASH_ATTACK_SEC,
                decay_mult,
                0.0,
                decay_mult,
                self.sample_rate,
            );
            self.last_decay_mult = decay_mult;
        }
        let amp = self.amp_env.process();
        let scaled_pitch_inv_sr = final_pitch * self.sample_rate_inv;
        let mut m = [0.0_f32; CYMBAL_OSC_COUNT];
        for (i, slot) in m.iter_mut().enumerate() {
            let wf = if i % 2 == 0 {
                Waveform::Triangle
            } else {
                Waveform::Sine
            };
            *slot = self.oscs[i].process_sample(CRASH_MODE_FREQS[i] * scaled_pitch_inv_sr, wf);
        }
        let mode_sum = m[0] + m[1] + m[2] + m[3] + m[4] + m[5];
        let mode_rm = (m[0] * m[1]) + (m[2] * m[3]) + (m[4] * m[5]);
        let raw_n = self.noise.process_sample();
        let n = if self.sample_rate <= NOISE_PSD_REF_SAMPLE_RATE {
            raw_n
        } else {
            raw_n * self.noise_sr_scale
        };
        // Zero-DC bronze edge splash + faster natural air-damping on > 4.6 kHz sizzle.
        let splash_env = amp * amp;
        let edge_attack = m[5] * splash_env * (CRASH_STICK_SNAP * 0.45);
        let bronze_excite = (n * CRASH_NOISE_MIX
            + mode_sum * CRASH_SUM_OSC_MIX
            + mode_rm * CRASH_RM_OSC_MIX
            + edge_attack)
            * amp;
        let filter_freq =
            (CRASH_FILTER_BASE_FREQ * final_pitch).clamp(CRASH_FILTER_MIN_HZ, CRASH_FILTER_MAX_HZ);
        if (filter_freq - self.last_filter_freq).abs() > FILTER_UPDATE_TOL_HZ {
            self.cached_coeffs =
                BiquadCoeffs::bandpass(self.sample_rate, filter_freq, CRASH_FILTER_Q);
            self.last_filter_freq = filter_freq;
        }
        let body = self.filter.process(bronze_excite, &self.cached_coeffs);
        self.shimmer_hp_lp_state +=
            self.shimmer_hp_coeff * (bronze_excite - self.shimmer_hp_lp_state);
        let shimmer_hi = bronze_excite - self.shimmer_hp_lp_state;
        let hf_air_decay = 0.30 + 1.75 * splash_env;
        let combined = body + shimmer_hi * (CRASH_SHIMMER_GAIN * hf_air_decay);
        self.lp_state += self.lp_coeff * (combined - self.lp_state);
        self.lp2_state += self.lp_coeff * (self.lp_state - self.lp2_state);
        soft_clip_cubic(self.lp2_state * CRASH_SAT_DRIVE) * CRASH_OUTPUT_GAIN
    }
}

#[derive(Debug, Clone)]
pub struct RideSynth {
    pub sample_rate: f32,
    pub sample_rate_inv: f32,
    pub oscs: [LiteOscillator; CYMBAL_OSC_COUNT],
    pub noise: LiteNoise,
    pub amp_env: LiteEnvelope,
    pub filter: Df2tBiquadState,
    cached_coeffs: BiquadCoeffs,
    last_filter_freq: f32,
    last_decay_mult: f32,
    shimmer_hp_lp_state: f32,
    shimmer_hp_coeff: f32,
    lp_state: f32,
    lp2_state: f32,
    lp_coeff: f32,
    tone_lp: f32,
    noise_sr_scale: f32,
}

impl RideSynth {
    #[inline]
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sample_rate = clamp_sample_rate(sample_rate);
        let top_hz = cymbal_bandlimit_hz(sample_rate);
        Self {
            sample_rate,
            sample_rate_inv: 1.0 / sample_rate,
            oscs: core::array::from_fn(|i| LiteOscillator {
                phase: crate::fast_math::ext::MissingFloatExt::fract(
                    i as f32 * CYMBAL_INIT_PHASE_STEP,
                ),
                ..Default::default()
            }),
            noise: LiteNoise::default(),
            amp_env: LiteEnvelope::default(),
            filter: Df2tBiquadState::new(),
            cached_coeffs: BiquadCoeffs::default(),
            last_filter_freq: -1.0,
            last_decay_mult: -1.0,
            shimmer_hp_lp_state: 0.0,
            shimmer_hp_coeff: one_pole_lp_coeff(CYMBAL_SHIMMER_HP_CUTOFF_HZ, sample_rate),
            lp_state: 0.0,
            lp2_state: 0.0,
            lp_coeff: one_pole_lp_coeff(top_hz, sample_rate),
            tone_lp: 0.0,
            noise_sr_scale: white_noise_psd_scale(sample_rate),
        }
    }

    #[inline]
    pub const fn trigger(&mut self) {
        self.amp_env.trigger();
        self.tone_lp = 0.0;
    }

    #[inline]
    pub fn process_with_tone(
        &mut self,
        pitch: f32,
        decay: f32,
        master: f32,
        fine: f32,
        tone: f32,
    ) -> f32 {
        let raw = self.process(pitch, decay, master, fine);
        apply_drum_tone_tilt(
            raw,
            tone,
            self.sample_rate,
            CYMBAL_TONE_TILT_HZ,
            &mut self.tone_lp,
        )
    }

    #[inline]
    pub fn process(&mut self, pitch: f32, decay: f32, master: f32, fine: f32) -> f32 {
        let final_pitch = (pitch * 2.0 * master * fine).max(RIDE_MIN_PITCH);
        let decay_mult = (decay * 2.0).max(RIDE_MIN_DECAY);

        if (decay_mult - self.last_decay_mult).abs() > f32::EPSILON {
            self.amp_env.set_params(
                RIDE_ATTACK_SEC,
                RIDE_DECAY_BASE * decay_mult,
                0.0,
                RIDE_DECAY_BASE * decay_mult,
                self.sample_rate,
            );
            self.last_decay_mult = decay_mult;
        }
        let amp = self.amp_env.process();
        let scaled_pitch_inv_sr = final_pitch * self.sample_rate_inv;
        let mut m = [0.0_f32; CYMBAL_OSC_COUNT];
        for (i, slot) in m.iter_mut().enumerate() {
            let wf = if i % 2 == 0 {
                Waveform::Sine
            } else {
                Waveform::Triangle
            };
            *slot = self.oscs[i].process_sample(RIDE_MODE_FREQS[i] * scaled_pitch_inv_sr, wf);
        }
        let bell_sum = m[0] + m[1] * 0.72 + m[2] * 0.54 + m[3] * 0.45 + m[4] * 0.38 + m[5] * 0.32;
        let bell_rm = (m[0] * m[1]) + (m[2] * m[3]) + (m[4] * m[5]);
        let raw_n = self.noise.process_sample();
        let n = if self.sample_rate <= NOISE_PSD_REF_SAMPLE_RATE {
            raw_n
        } else {
            raw_n * self.noise_sr_scale
        };
        // Zero-DC wooden stick-tip bell ping + natural faster high-frequency shimmer damping.
        let ping_env = amp * amp;
        let bell_ping = (m[3] * 0.65 + m[4] * 0.55) * ping_env * RIDE_STICK_SNAP;
        let bronze_excite = (bell_sum * RIDE_SUM_OSC_MIX
            + bell_rm * RIDE_RM_OSC_MIX
            + n * RIDE_NOISE_MIX
            + bell_ping)
            * amp;
        let filter_freq =
            (RIDE_FILTER_BASE_FREQ * final_pitch).clamp(RIDE_FILTER_MIN_HZ, RIDE_FILTER_MAX_HZ);
        if (filter_freq - self.last_filter_freq).abs() > FILTER_UPDATE_TOL_HZ {
            self.cached_coeffs =
                BiquadCoeffs::bandpass(self.sample_rate, filter_freq, RIDE_FILTER_Q);
            self.last_filter_freq = filter_freq;
        }
        let body = self.filter.process(bronze_excite, &self.cached_coeffs);
        self.shimmer_hp_lp_state +=
            self.shimmer_hp_coeff * (bronze_excite - self.shimmer_hp_lp_state);
        let shimmer_hi = bronze_excite - self.shimmer_hp_lp_state;
        let hf_air_decay = 0.48 + 0.92 * amp;
        let combined = body + shimmer_hi * (RIDE_SHIMMER_GAIN * hf_air_decay);
        self.lp_state += self.lp_coeff * (combined - self.lp_state);
        self.lp2_state += self.lp_coeff * (self.lp_state - self.lp2_state);
        soft_clip_cubic(self.lp2_state * RIDE_SAT_DRIVE) * RIDE_OUTPUT_GAIN
    }
}

#[derive(Debug, Clone)]
pub struct CowbellSynth {
    pub sample_rate: f32,
    pub sample_rate_inv: f32,
    pub osc1: LiteOscillator,
    pub osc2: LiteOscillator,
    pub clave_osc: LiteOscillator,
    pub noise: LiteNoise,
    pub amp_env: LiteEnvelope,
    pub filter: Df2tBiquadState,
    pub time: f32,
    cached_coeffs: BiquadCoeffs,
    last_filter_freq: f32,
    last_filter_q: f32,
    last_decay_sec: f32,
    click_hp_state: f32,
    click_lp_state: f32,
    click_hp_coeff: f32,
    click_lp_coeff: f32,
    tone_lp: f32,
}

impl CowbellSynth {
    #[inline]
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sample_rate = clamp_sample_rate(sample_rate);
        Self {
            sample_rate,
            sample_rate_inv: 1.0 / sample_rate,
            osc1: LiteOscillator::default(),
            osc2: LiteOscillator::default(),
            clave_osc: LiteOscillator::default(),
            noise: LiteNoise::default(),
            amp_env: LiteEnvelope::default(),
            filter: Df2tBiquadState::new(),
            time: 0.0,
            cached_coeffs: BiquadCoeffs::default(),
            last_filter_freq: -1.0,
            last_filter_q: -1.0,
            last_decay_sec: -1.0,
            click_hp_state: 0.0,
            click_lp_state: 0.0,
            click_hp_coeff: one_pole_lp_coeff(COWBELL_CLICK_HP_HZ, sample_rate),
            click_lp_coeff: one_pole_lp_coeff(COWBELL_CLICK_LP_HZ, sample_rate),
            tone_lp: 0.0,
        }
    }

    #[inline]
    pub const fn trigger(&mut self) {
        if self.amp_env.is_idle() {
            self.osc1.phase = 0.0;
            self.osc2.phase = 0.0;
            self.clave_osc.phase = 0.0;
        }
        self.amp_env.trigger();
        self.time = 0.0;
        self.tone_lp = 0.0;
    }

    #[inline]
    pub fn process_with_tone(
        &mut self,
        pitch: f32,
        decay: f32,
        master: f32,
        fine: f32,
        tone: f32,
    ) -> f32 {
        let safe_tone = if tone.is_finite() {
            tone.clamp(0.0, 1.0)
        } else {
            NEUTRAL_TONE
        };
        let shaped = self.render_core(pitch, decay, master, fine, safe_tone);
        if (safe_tone - NEUTRAL_TONE).abs() <= TONE_BYPASS_EPS {
            shaped
        } else {
            apply_drum_tone_tilt(
                shaped,
                safe_tone,
                self.sample_rate,
                COWBELL_TONE_TILT_HZ,
                &mut self.tone_lp,
            )
        }
    }

    #[inline]
    pub fn process(&mut self, pitch: f32, decay: f32, master: f32, fine: f32) -> f32 {
        self.render_core(pitch, decay, master, fine, NEUTRAL_TONE)
    }

    #[inline]
    fn render_core(&mut self, pitch: f32, decay: f32, master: f32, fine: f32, tone: f32) -> f32 {
        let tilt = (tone - NEUTRAL_TONE) * COWBELL_TONE_SPAN;
        let final_pitch = (pitch * COWBELL_PITCH_SCALE * master * fine).max(COWBELL_MIN_PITCH);
        let pitch_bright =
            ((final_pitch - COWBELL_BRIGHT_PITCH_KNEE) / COWBELL_BRIGHT_PITCH_SPAN).clamp(0.0, 1.0);
        let bright_drive = tilt.max(0.0).max(pitch_bright);
        let effective_tilt = if bright_drive > 0.0 {
            bright_drive
        } else {
            tilt
        };
        let decay_sec = compute_cowbell_decay_sec(decay);
        self.time += self.sample_rate_inv;

        if (decay_sec - self.last_decay_sec).abs() > f32::EPSILON {
            self.amp_env.set_params(
                COWBELL_ATTACK_SEC,
                decay_sec,
                0.0,
                decay_sec,
                self.sample_rate,
            );
            self.last_decay_sec = decay_sec;
        }

        let amp = self.amp_env.process();
        let strike_bend = 1.0 + (amp * amp) * COWBELL_STRIKE_BEND_DEPTH;
        let scaled_pitch_inv_sr = final_pitch * strike_bend * self.sample_rate_inv;
        let s1_fund = crate::fast_math::fast_sin_norm(self.osc1.phase);
        let s2_fund = crate::fast_math::fast_sin_norm(self.osc2.phase);
        let s1_raw = self
            .osc1
            .process_sample(COWBELL_OSC1_FREQ * scaled_pitch_inv_sr, Waveform::Square);
        let s2_raw = self
            .osc2
            .process_sample(COWBELL_OSC2_FREQ * scaled_pitch_inv_sr, Waveform::Square);
        let s1 = COWBELL_OSC1_FUND_MIX * s1_fund
            + COWBELL_OSC1_SQUARE_MIX * soft_clip_cubic(s1_raw * COWBELL_SQUARE_DRIVE);
        let s2 = COWBELL_OSC2_FUND_MIX * s2_fund
            + COWBELL_OSC2_SQUARE_MIX * soft_clip_cubic(s2_raw * COWBELL_SQUARE_DRIVE);
        let s_clave = self
            .clave_osc
            .process_sample(COWBELL_CLAVE_FREQ * scaled_pitch_inv_sr, Waveform::Sine);

        let raw_click_n = self.noise.process_sample();
        self.click_lp_state += self.click_lp_coeff * (raw_click_n - self.click_lp_state);
        self.click_hp_state += self.click_hp_coeff * (self.click_lp_state - self.click_hp_state);
        let rim_click_band = self.click_lp_state - self.click_hp_state;
        let click_env = (self.time * COWBELL_CLICK_DECAY_RATE).fast_exp();

        let s1_w = (COWBELL_OSC1_BASE_W - COWBELL_OSC1_TILT_SLOPE * effective_tilt)
            .clamp(COWBELL_OSC1_MIN_W, COWBELL_OSC1_MAX_W);
        let s2_w = (COWBELL_OSC2_BASE_W + COWBELL_OSC2_TILT_SLOPE * effective_tilt)
            .clamp(COWBELL_OSC2_MIN_W, COWBELL_OSC2_MAX_W);
        let rm_w = if effective_tilt >= 0.0 {
            COWBELL_RM_BASE_W + COWBELL_RM_BRIGHT_SLOPE * effective_tilt
        } else {
            (COWBELL_RM_BASE_W + COWBELL_RM_DARK_SLOPE * effective_tilt).max(0.0)
        };
        let clave_body_w = if effective_tilt >= 0.0 {
            COWBELL_CLAVE_BODY_BASE_W + COWBELL_CLAVE_BODY_BRIGHT_SLOPE * effective_tilt
        } else {
            COWBELL_CLAVE_BODY_BASE_W * (1.0 + effective_tilt).max(0.0)
        };
        let clave_direct_w = COWBELL_CLAVE_DIRECT_SLOPE * bright_drive;
        let rim_click_w = COWBELL_RIM_CLICK_SLOPE * bright_drive;
        let body_tilt_scale = if bright_drive > 0.0 {
            (1.0 - COWBELL_BODY_TILT_ATTEN * bright_drive).max(COWBELL_BODY_TILT_MIN)
        } else {
            1.0
        };
        let metallic_edge = if bright_drive > 0.0 {
            soft_clip_cubic(s2 * COWBELL_METALLIC_CLIP_DRIVE)
                * (COWBELL_METALLIC_EDGE_SLOPE * bright_drive)
        } else {
            0.0
        };

        let wood_body = s1 * s1_w
            + s2 * s2_w
            + (s1_fund * s2_fund) * rm_w
            + s_clave * clave_body_w
            + metallic_edge;
        let stick_snap = (amp * amp * amp)
            * (COWBELL_SNAP_BASE + COWBELL_SNAP_TILT_SLOPE * effective_tilt).max(COWBELL_SNAP_MIN);
        let mixed = (wood_body + stick_snap) * amp;

        let freq_tilt = if effective_tilt >= 0.0 {
            1.0 + COWBELL_FREQ_BRIGHT_SLOPE * effective_tilt
        } else {
            1.0 + COWBELL_FREQ_DARK_SLOPE * effective_tilt
        };
        let filter_freq = (COWBELL_FILTER_BASE_FREQ * final_pitch * freq_tilt)
            .clamp(COWBELL_FILTER_MIN_HZ, COWBELL_FILTER_MAX_HZ);
        let q = COWBELL_BASE_Q - COWBELL_BRIGHT_Q_DROP * bright_drive;
        if (filter_freq - self.last_filter_freq).abs() > FILTER_UPDATE_TOL_HZ
            || (q - self.last_filter_q).abs() > FILTER_UPDATE_TOL_HZ
        {
            self.cached_coeffs = BiquadCoeffs::bandpass(self.sample_rate, filter_freq, q);
            self.last_filter_freq = filter_freq;
            self.last_filter_q = q;
        }
        let filtered = self.filter.process(mixed, &self.cached_coeffs) * body_tilt_scale;
        let metallic_air = mixed * COWBELL_AIR_SHEEN_BLEND;
        let clave_presence =
            (s_clave * clave_direct_w + rim_click_band * click_env * rim_click_w) * amp;
        soft_clip_cubic((filtered + metallic_air + clave_presence) * COWBELL_SAT_DRIVE)
            * COWBELL_OUTPUT_GAIN
    }
}
