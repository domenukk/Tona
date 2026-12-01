//! Zero-allocation phonetic consonant synthesizer, place/manner-exact alternating-polarity
//! fricative bank, and pure `KLGLOTT88` `AH` glottal aspiration shaper (`formant_v6`).

use core::f32::consts::{PI, TAU};

use super::{
    FormantResonator,
    phonology::{ConsonantArticulation, ConsonantManner, ConsonantPlace},
    phonology_clusters::FormantSyllablePlan,
};

/// Raised-cosine edge fraction for voiced fricatives and sibilant codas.
const VOICED_FRIC_EDGE_FRAC: f32 = 0.26;
const CODA_FRIC_EDGE_FRAC: f32 = 0.30;
/// Soft asymmetric unvoiced fricative envelope (`0..0.34` rise, `0.34..0.76` plateau, `0.76..0.92` fall).
const UNVOICED_FRIC_RISE_END: f32 = 0.34;
const UNVOICED_FRIC_PLATEAU_END: f32 = 0.76;
const UNVOICED_FRIC_FALL_END: f32 = 0.92;
const UNVOICED_FRIC_VOICE_START: f32 = 0.85;
const UNVOICED_FRIC_ORAL_FLOOR: f32 = 0.15;
/// Pure `KLGLOTT88` `/h/` plateau envelope + `[ɦ]` voiced-breathy post-onset carryover.
const H_RISE_END: f32 = 0.32;
const H_PLATEAU_END: f32 = 0.64;
const H_VOICE_START: f32 = 0.48;
const H_CARRYOVER_RATIO: f32 = 0.42;
const H_CARRYOVER_SEC: f32 = 0.028;
const H_ONSET_OQ_BOOST: f32 = 0.10;
const H_CARRYOVER_OQ_BOOST: f32 = 0.06;
/// Glottal aspiration `AH` filter cutoffs (`-6 dB/oct` above `1,050 Hz` cancelling `+6 dB/oct` lip radiation).
const ASPIR_HP_HZ: f32 = 280.0;
const ASPIR_TILT_LP_HZ: f32 = 1_050.0;
/// Minimum consonant duration in seconds worth synthesizing as a distinct phonetic segment.
const MIN_CONSONANT_SEC: f32 = 0.008;
/// Minimum steady vowel span preserved between onset and coda consonants (seconds).
const MIN_VOWEL_CORE_SEC: f32 = 0.032;
/// Buffer before note release where coda consonants finish tapering (seconds).
const CODA_END_GUARD_SEC: f32 = 0.005;
/// Nominal duration and max note share for two-stage coda clusters (`pre_coda` + `coda`).
const CLUSTER_CODA_NOMINAL_SEC: f32 = 0.072;
const CLUSTER_CODA_MAX_FRAC: f32 = 0.28;
/// Share of a two-stage coda allocated to `pre_coda` (`55% pre_coda + 45% coda`).
pub(super) const PRE_CODA_SPLIT_FRAC: f32 = 0.55;
/// Duration of post-onset voiced sonorant glide (`bl, fl, ky, sw, sm, sn`) and `62 ms` American `/ɹ/`.
pub(super) const ONSET_GLIDE_SEC: f32 = 0.030;
pub(super) const RHOTIC_ONSET_GLIDE_SEC: f32 = 0.062;
/// Clear lateral `/l/` steady tongue-tip hold fraction and `F2` amplitude factor.
pub(super) const LATERAL_CLEAR_HOLD_FRAC: f32 = 0.68;
const LATERAL_CLEAR_F2_SCALE: f32 = 0.50;
/// Center frequencies and bandwidths (Hz) of the silky singer breath-air bandpass.
const BREATH_AIR_LOW_HZ: f32 = 3_050.0;
const BREATH_AIR_LOW_BW_HZ: f32 = 1_600.0;
const BREATH_AIR_HIGH_HZ: f32 = 6_500.0;
const BREATH_AIR_HIGH_BW_HZ: f32 = 2_800.0;
/// Manner/place-exact pre-filter corners and sample-rate-invariant silk low-pass ceilings (Hz).
const FRIC_MID_HP_HZ: f32 = 1_950.0;
const SIBILANT_STAGE2_HP_HZ: f32 = 3_800.0;
const SOFT_FRIC_HP_HZ: f32 = 1_050.0;
const PINK_LP_CORNER_HZ: f32 = 3_100.0;
const SIBILANT_SILK_LP_HZ: f32 = 11_200.0;
const ALV_AFFRICATE_SILK_LP_HZ: f32 = 11_000.0;
const SOFT_FRIC_SILK_LP_HZ: f32 = 10_000.0;
const POSTALV_SILK_LP_HZ: f32 = 6_400.0;
const AFFRICATE_SILK_LP_HZ: f32 = 6_800.0;
const ALV_STOP_SILK_LP_HZ: f32 = 10_400.0;
const VELAR_STOP_SILK_LP_HZ: f32 = 6_400.0;
const LABIAL_STOP_SILK_LP_HZ: f32 = 5_800.0;
const SILK_NYQUIST_FRAC: f32 = 0.45;
const REF_WHITE_PSD_SR_HZ: f32 = 48_000.0;
/// Oral formant attenuation floor and peak murmur gain during full nasal occlusion (`/m, n, ŋ/`).
const NASAL_ORAL_FLOOR: f32 = 0.10;
const NASAL_MURMUR_PEAK: f32 = 0.95;
/// Sibilant fraction, closure end, and burst scale in `/sk, st, sp/` onset clusters.
const CLUSTER_SIB_END: f32 = 0.68;
const CLUSTER_CLOSURE_END: f32 = 0.80;
const CLUSTER_BURST_SCALE: f32 = 0.52;
/// Unvoiced plosive silent occlusion, `C^1` burst, and pure vowel-cavity VOT boundaries.
const PLOSIVE_CLOSURE_END: f32 = 0.22;
const PLOSIVE_BURST_END: f32 = 0.44;
const PLOSIVE_VOT_VOICE_START: f32 = 0.80;
/// Voiced plosive onset occlusion and short locus-burst boundaries.
const VOICED_STOP_OCCLUSION_END: f32 = 0.56;
const VOICED_STOP_BURST_END: f32 = 0.78;
/// Coda stop silent-closure and voiced-closure fractions before silky word-final release tap.
const CODA_STOP_FADE_END: f32 = 0.24;
const CODA_STOP_CLOSURE_END: f32 = 0.64;
const CODA_VOICED_STOP_FADE_END: f32 = 0.30;
const CODA_VOICED_STOP_HOLD_END: f32 = 0.74;
const CODA_UNVOICED_TAP_GAIN: f32 = 0.78;
const CODA_VOICED_TAP_GAIN: f32 = 0.90;
/// Gentle tract-length coupling applied to fricative resonances (`0.5 + 0.5 * tract_scale`).
const FRICATIVE_TRACT_BLEND: f32 = 0.50;
const MIN_PRIMARY_CONSONANT_FC_HZ: f32 = 240.0;
const MIN_CONSONANT_FC_HZ: f32 = 360.0;
const MAX_CONSONANT_NYQUIST_RATIO: f32 = 0.43;
const MIN_CONSONANT_SR_HZ: f32 = 1_000.0;
const FILTER_DENORMAL_FLOOR: f32 = 1.0e-30;

#[inline]
#[must_use]
const fn sanitize_consonant_sr(sample_rate: f32) -> f32 {
    if sample_rate.is_finite() && sample_rate > 0.0 {
        sample_rate.max(MIN_CONSONANT_SR_HZ)
    } else {
        crate::constants::DEFAULT_SAMPLE_RATE
    }
}

#[inline]
#[must_use]
const fn flush_denormal(x: f32) -> f32 {
    if x.is_finite() && x.abs() >= FILTER_DENORMAL_FLOOR {
        x
    } else {
        0.0
    }
}

/// Returns the post-onset voiced sonorant glide span (`62 ms` for retroflex `/ɹ/`, `30 ms` otherwise).
#[inline]
#[must_use]
pub(super) const fn onset_glide_duration_sec(glide: Option<ConsonantPlace>) -> f32 {
    match glide {
        Some(ConsonantPlace::Retroflex) => RHOTIC_ONSET_GLIDE_SEC,
        Some(_) => ONSET_GLIDE_SEC,
        None => 0.0,
    }
}

/// Pre-computed timing boundaries (in note-local seconds) for one sung syllable.
#[derive(Debug, Clone, Copy)]
pub(super) struct SyllableSegmentTiming {
    pub onset_sec: f32,
    pub coda_start_sec: f32,
    pub coda_sec: f32,
}

impl SyllableSegmentTiming {
    /// Computes click-safe onset and (single or two-stage) coda durations scaled to `note_dur_sec`.
    #[must_use]
    pub(super) fn from_plan(
        plan: &FormantSyllablePlan,
        note_dur_sec: f32,
        enable_onset: bool,
        enable_coda: bool,
    ) -> Self {
        if plan.moraic_nasal_only {
            return Self {
                onset_sec: 0.0,
                coda_start_sec: note_dur_sec,
                coda_sec: 0.0,
            };
        }
        let onset_raw = if enable_onset {
            plan.onset
                .map_or(0.0, |c| c.nominal_sec.min(note_dur_sec * c.max_note_frac))
        } else {
            0.0
        };
        let onset_sec = if onset_raw >= MIN_CONSONANT_SEC {
            onset_raw
        } else {
            0.0
        };

        let coda_raw = if enable_coda {
            match (plan.pre_coda, plan.coda) {
                (Some(_), Some(_)) => {
                    CLUSTER_CODA_NOMINAL_SEC.min(note_dur_sec * CLUSTER_CODA_MAX_FRAC)
                }
                (None, Some(c)) => c.nominal_sec.min(note_dur_sec * c.max_note_frac),
                _ => 0.0,
            }
        } else {
            0.0
        };
        let guard = CODA_END_GUARD_SEC.min(note_dur_sec * 0.06);
        let max_coda = (note_dur_sec - onset_sec - MIN_VOWEL_CORE_SEC - guard).max(0.0);
        let clamped_coda = coda_raw.min(max_coda);
        let coda_sec = if clamped_coda >= MIN_CONSONANT_SEC {
            clamped_coda
        } else {
            0.0
        };
        let coda_start_sec = if coda_sec > 0.0 {
            (note_dur_sec - coda_sec - guard).max(onset_sec + MIN_VOWEL_CORE_SEC)
        } else {
            note_dur_sec
        };
        Self {
            onset_sec,
            coda_start_sec,
            coda_sec,
        }
    }
}

/// Per-sample articulation frame returned by [`ConsonantSynthState::process_frame`].
#[derive(Debug, Clone, Copy)]
pub(super) struct ConsonantFrame {
    /// Multiplier on voiced glottal excitation (`0.0` during unvoiced sibilant/stop, `1.0` in vowel).
    pub voiced_gain: f32,
    /// Multiplier on oral formant resonators (`~0.10` during `/m, n, ŋ/` closure, `1.0` in vowel).
    pub oral_scale: f32,
    /// Active nasal murmur strength (`0.0..0.96`) and low/upper pole frequencies in Hz.
    pub nasal_gain: f32,
    pub nasal_pole_hz: f32,
    pub nasal_upper_pole_hz: f32,
    /// Pure `KLGLOTT88` `AH` vowel-resonator aspiration gain (`/h/`, `[ɦ]`, and plosive VOT).
    pub tract_aspirate: f32,
    /// Direct band-shaped fricative / plosive-burst audio sample (before note velocity scaling).
    pub frication_out: f32,
    /// Low voice-bar boost during voiced plosives/fricatives (`/b, d, g, v, z/`).
    pub voice_bar_gain: f32,
    /// Parallel `F2` amplitude factor (`0.50` during clear lateral `/l/` hold, `1.0` in vowel).
    pub f2_scale: f32,
    /// Additive Fant-LF open-quotient `O_q` boost for breathy `/h/` + `[ɦ]` and VOT voice onset.
    pub oq_boost: f32,
}

impl ConsonantFrame {
    #[must_use]
    pub(super) const fn open_vowel(base_nasal: f32) -> Self {
        Self {
            voiced_gain: 1.0,
            oral_scale: 1.0 - 0.14 * base_nasal,
            nasal_gain: base_nasal,
            nasal_pole_hz: 275.0,
            nasal_upper_pole_hz: 1_720.0,
            tract_aspirate: 0.0,
            frication_out: 0.0,
            voice_bar_gain: 0.0,
            f2_scale: 1.0,
            oq_boost: 0.0,
        }
    }
}

#[derive(Clone, Copy)]
struct CodaReleaseMode {
    unreleased_stop: bool,
    tap_scale: f32,
    entry_voiced: bool,
}

/// Zero-allocation filter bank for consonant frication, `C^1` stop bursts, `AH` `/h/`, and breath air.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ConsonantSynthState {
    fric_band_1: FormantResonator,
    fric_band_2: FormantResonator,
    air_band_1: FormantResonator,
    air_band_2: FormantResonator,
    hp_lp_state: f32,
    sib_hp_state: f32,
    soft_hp_state: f32,
    pink_state: f32,
    silk_lp_state: f32,
    asp_hp_state: f32,
    asp_lp_state: f32,
    sm_voiced: f32,
    sm_oral: f32,
    sm_nasal: f32,
    sm_vbar: f32,
    sm_f2_scale: f32,
    sm_oq_boost: f32,
    sm_init: bool,
}

impl ConsonantSynthState {
    /// Clears frication resonators and one-pole states during silent/voiced stop occlusions so
    /// burst releases start cleanly with zero stale filter history.
    #[inline]
    const fn reset_frication_filters(&mut self) {
        self.fric_band_1.reset();
        self.fric_band_2.reset();
        self.hp_lp_state = 0.0;
        self.sib_hp_state = 0.0;
        self.soft_hp_state = 0.0;
        self.pink_state = 0.0;
        self.silk_lp_state = 0.0;
    }

    /// Shapes white noise into silky `3.05 + 6.50 kHz` singer aspiration air (zero muddy low hiss).
    #[inline]
    pub(super) fn process_breath_air(
        &mut self,
        white: f32,
        tract_scale: f32,
        sample_rate: f32,
    ) -> f32 {
        let safe_sr = sanitize_consonant_sr(sample_rate);
        let psd_scale = libm::sqrtf((safe_sr / REF_WHITE_PSD_SR_HZ).clamp(0.25, 4.0));
        let scaled_white = white * psd_scale;
        let scale = FRICATIVE_TRACT_BLEND + (1.0 - FRICATIVE_TRACT_BLEND) * tract_scale;
        let max_fc = (safe_sr * MAX_CONSONANT_NYQUIST_RATIO).max(MIN_CONSONANT_FC_HZ);
        let lo = self.air_band_1.process(
            scaled_white,
            (BREATH_AIR_LOW_HZ * scale).min(max_fc),
            BREATH_AIR_LOW_BW_HZ,
            safe_sr,
        );
        let hi = self.air_band_2.process(
            scaled_white,
            (BREATH_AIR_HIGH_HZ * scale).min(max_fc),
            BREATH_AIR_HIGH_BW_HZ,
            safe_sr,
        );
        0.54 * lo + 0.46 * hi
    }

    /// Pure `KLGLOTT88` `AH` glottal aspiration source (`280 Hz` HPF + `1,050 Hz` `-6 dB/oct` tilt
    /// cancelling `+6 dB/oct` lip radiation, `sqrt(sr / 48000)` PSD-normalized) for `/h/`, `[ɦ]`,
    /// and unvoiced plosive vowel-cavity VOT.
    #[inline]
    pub(super) fn process_glottal_aspiration(&mut self, white: f32, sample_rate: f32) -> f32 {
        let safe_sr = sanitize_consonant_sr(sample_rate);
        let psd_scale = libm::sqrtf((safe_sr / REF_WHITE_PSD_SR_HZ).clamp(0.25, 4.0));
        let sw = white * psd_scale;
        let hp_alpha = (1.0 - libm::expf(-TAU * ASPIR_HP_HZ / safe_sr)).clamp(0.005, 0.75);
        self.asp_hp_state = flush_denormal(self.asp_hp_state + hp_alpha * (sw - self.asp_hp_state));
        let w_hp = sw - self.asp_hp_state;
        let lp_alpha = (1.0 - libm::expf(-TAU * ASPIR_TILT_LP_HZ / safe_sr)).clamp(0.01, 0.90);
        self.asp_lp_state =
            flush_denormal(self.asp_lp_state + lp_alpha * (w_hp - self.asp_lp_state));
        0.90 * self.asp_lp_state + 0.10 * w_hp
    }

    /// Generates sample-rate-invariant, manner/place-exact frication or locus-burst audio using
    /// 2-pole sibilant HPF on `/s, z, ts/` and Klatt alternating-polarity constructive bandpass.
    #[inline]
    fn shape_frication(
        &mut self,
        white: f32,
        cons: ConsonantArticulation,
        tract_scale: f32,
        sample_rate: f32,
    ) -> f32 {
        let safe_sr = sanitize_consonant_sr(sample_rate);
        let psd_scale = libm::sqrtf((safe_sr / REF_WHITE_PSD_SR_HZ).clamp(0.25, 4.0));
        let sw = white * psd_scale;

        let mid_alpha = (1.0 - libm::expf(-TAU * FRIC_MID_HP_HZ / safe_sr)).clamp(0.02, 0.92);
        self.hp_lp_state = flush_denormal(self.hp_lp_state + mid_alpha * (sw - self.hp_lp_state));
        let hp_mid = sw - self.hp_lp_state;

        let sib_alpha =
            (1.0 - libm::expf(-TAU * SIBILANT_STAGE2_HP_HZ / safe_sr)).clamp(0.02, 0.94);
        self.sib_hp_state =
            flush_denormal(self.sib_hp_state + sib_alpha * (hp_mid - self.sib_hp_state));
        let hp_sib = hp_mid - self.sib_hp_state;

        let soft_alpha = (1.0 - libm::expf(-TAU * SOFT_FRIC_HP_HZ / safe_sr)).clamp(0.01, 0.88);
        self.soft_hp_state =
            flush_denormal(self.soft_hp_state + soft_alpha * (sw - self.soft_hp_state));
        let hp_soft = sw - self.soft_hp_state;

        let pink_alpha = (1.0 - libm::expf(-TAU * PINK_LP_CORNER_HZ / safe_sr)).clamp(0.02, 0.95);
        self.pink_state = flush_denormal(self.pink_state + pink_alpha * (sw - self.pink_state));
        let pink = self.pink_state;

        let (src, w1, w2, bw2_mult, silk_target) = match cons.manner {
            ConsonantManner::SibilantAlveolar | ConsonantManner::SibilantStopCluster => {
                (hp_sib, 0.64, -0.58, 1.25, SIBILANT_SILK_LP_HZ)
            }
            ConsonantManner::SibilantPostalveolar => (
                0.88 * hp_mid + 0.12 * sw,
                0.72,
                -0.46,
                1.15,
                POSTALV_SILK_LP_HZ,
            ),
            ConsonantManner::Affricate if cons.place == ConsonantPlace::Alveolar => {
                (hp_sib, 0.64, -0.56, 1.25, ALV_AFFRICATE_SILK_LP_HZ)
            }
            ConsonantManner::Affricate => (
                0.88 * hp_mid + 0.12 * sw,
                0.70,
                -0.48,
                1.15,
                AFFRICATE_SILK_LP_HZ,
            ),
            ConsonantManner::FricativeSoft => (
                0.85 * hp_soft + 0.15 * sw,
                0.56,
                -0.44,
                1.45,
                SOFT_FRIC_SILK_LP_HZ,
            ),
            _ if cons.place == ConsonantPlace::Bilabial => (
                0.34 * sw + 0.66 * pink,
                0.76,
                0.30,
                1.15,
                LABIAL_STOP_SILK_LP_HZ,
            ),
            _ if cons.place == ConsonantPlace::Velar => (
                0.50 * sw + 0.50 * pink,
                0.82,
                0.24,
                1.10,
                VELAR_STOP_SILK_LP_HZ,
            ),
            _ => (
                0.82 * hp_mid + 0.18 * sw,
                0.62,
                -0.52,
                1.25,
                ALV_STOP_SILK_LP_HZ,
            ),
        };

        let f_scale = FRICATIVE_TRACT_BLEND + (1.0 - FRICATIVE_TRACT_BLEND) * tract_scale;
        let max_fc = (safe_sr * MAX_CONSONANT_NYQUIST_RATIO).max(MIN_CONSONANT_FC_HZ);
        let f1 = (cons.primary_freq_hz * f_scale).clamp(MIN_PRIMARY_CONSONANT_FC_HZ, max_fc);
        let f2 = (cons.secondary_freq_hz * f_scale).clamp(MIN_CONSONANT_FC_HZ, max_fc);
        let b1 = self
            .fric_band_1
            .process(src, f1, cons.bandwidth_hz, safe_sr);
        let b2 = self
            .fric_band_2
            .process(src, f2, cons.bandwidth_hz * bw2_mult, safe_sr);
        let raw = w1 * b1 + w2 * b2;

        let silk_fc = silk_target.min(safe_sr * SILK_NYQUIST_FRAC);
        let silk_alpha = (1.0 - libm::expf(-TAU * silk_fc / safe_sr)).clamp(0.02, 0.98);
        self.silk_lp_state =
            flush_denormal(self.silk_lp_state + silk_alpha * (raw - self.silk_lp_state));
        self.silk_lp_state
    }

    /// Evaluates one sample of onset, onset-glide, `[ɦ]` carryover, open-vowel, or single/two-stage
    /// coda articulation with `3.5 ms` one-pole gain smoothing across all segment boundaries.
    pub(super) fn process_frame(
        &mut self,
        local_sec: f32,
        timing: SyllableSegmentTiming,
        plan: &FormantSyllablePlan,
        base_nasal: f32,
        (white, tract_scale, sample_rate): (f32, f32, f32),
    ) -> ConsonantFrame {
        const CONSONANT_GAIN_SMOOTH_TAU_SEC: f32 = 0.0035;
        let mut frame = if plan.moraic_nasal_only {
            let mut f = ConsonantFrame::open_vowel(base_nasal);
            f.voiced_gain = 0.92;
            f.oral_scale = NASAL_ORAL_FLOOR;
            f.nasal_gain = NASAL_MURMUR_PEAK;
            f.nasal_pole_hz = ConsonantPlace::Velar.nasal_pole_hz();
            f.nasal_upper_pole_hz = ConsonantPlace::Velar.nasal_upper_pole_hz();
            f
        } else if let Some(onset) = plan.onset
            && timing.onset_sec > 0.0
            && local_sec < timing.onset_sec
        {
            let u = (local_sec / timing.onset_sec).clamp(0.0, 1.0);
            self.eval_onset(onset, u, base_nasal, (white, tract_scale, sample_rate))
        } else if let Some(coda) = plan.coda
            && timing.coda_sec > 0.0
            && local_sec >= timing.coda_start_sec
        {
            let u = ((local_sec - timing.coda_start_sec) / timing.coda_sec).clamp(0.0, 1.0);
            if let Some(pre) = plan.pre_coda {
                if u < PRE_CODA_SPLIT_FRAC {
                    let pre_u = (u / PRE_CODA_SPLIT_FRAC).clamp(0.0, 1.0);
                    let pre_mode = CodaReleaseMode {
                        unreleased_stop: false,
                        tap_scale: 0.72,
                        entry_voiced: true,
                    };
                    self.eval_coda(
                        pre,
                        pre_u,
                        base_nasal,
                        pre_mode,
                        (white, tract_scale, sample_rate),
                    )
                } else {
                    let coda_u =
                        ((u - PRE_CODA_SPLIT_FRAC) / (1.0 - PRE_CODA_SPLIT_FRAC)).clamp(0.0, 1.0);
                    let stage2_mode = CodaReleaseMode {
                        unreleased_stop: plan.unreleased_stop,
                        tap_scale: plan.coda_tap_scale,
                        entry_voiced: pre.voiced
                            && !matches!(pre.manner, ConsonantManner::PlosiveVoiced),
                    };
                    self.eval_coda(
                        coda,
                        coda_u,
                        base_nasal,
                        stage2_mode,
                        (white, tract_scale, sample_rate),
                    )
                }
            } else {
                let single_mode = CodaReleaseMode {
                    unreleased_stop: plan.unreleased_stop,
                    tap_scale: plan.coda_tap_scale,
                    entry_voiced: true,
                };
                self.eval_coda(
                    coda,
                    u,
                    base_nasal,
                    single_mode,
                    (white, tract_scale, sample_rate),
                )
            }
        } else {
            eval_open_vowel_and_carryover(local_sec, timing, plan, base_nasal)
        };

        let safe_sr = sanitize_consonant_sr(sample_rate);
        if self.sm_init {
            let alpha = (1.0 - libm::expf(-1.0 / (CONSONANT_GAIN_SMOOTH_TAU_SEC * safe_sr)))
                .clamp(0.001, 1.0);
            self.sm_voiced =
                flush_denormal(self.sm_voiced + alpha * (frame.voiced_gain - self.sm_voiced));
            self.sm_oral = flush_denormal(self.sm_oral + alpha * (frame.oral_scale - self.sm_oral));
            self.sm_nasal =
                flush_denormal(self.sm_nasal + alpha * (frame.nasal_gain - self.sm_nasal));
            self.sm_vbar =
                flush_denormal(self.sm_vbar + alpha * (frame.voice_bar_gain - self.sm_vbar));
            self.sm_f2_scale =
                flush_denormal(self.sm_f2_scale + alpha * (frame.f2_scale - self.sm_f2_scale));
            self.sm_oq_boost =
                flush_denormal(self.sm_oq_boost + alpha * (frame.oq_boost - self.sm_oq_boost));
        } else {
            self.sm_voiced = frame.voiced_gain;
            self.sm_oral = frame.oral_scale;
            self.sm_nasal = frame.nasal_gain;
            self.sm_vbar = frame.voice_bar_gain;
            self.sm_f2_scale = frame.f2_scale;
            self.sm_oq_boost = frame.oq_boost;
            self.sm_init = true;
        }
        frame.voiced_gain = self.sm_voiced;
        frame.oral_scale = self.sm_oral;
        frame.nasal_gain = self.sm_nasal;
        frame.voice_bar_gain = self.sm_vbar;
        frame.f2_scale = self.sm_f2_scale;
        frame.oq_boost = self.sm_oq_boost;
        frame
    }

    fn eval_onset(
        &mut self,
        cons: ConsonantArticulation,
        u: f32,
        base_nasal: f32,
        noise_ctx: (f32, f32, f32),
    ) -> ConsonantFrame {
        match cons.manner {
            ConsonantManner::SibilantAlveolar
            | ConsonantManner::SibilantPostalveolar
            | ConsonantManner::FricativeSoft
            | ConsonantManner::Affricate
            | ConsonantManner::SibilantStopCluster
            | ConsonantManner::AspirateGlottal => {
                self.eval_fricative_onset(cons, u, base_nasal, noise_ctx)
            }
            ConsonantManner::PlosiveUnvoiced
            | ConsonantManner::PlosiveVoiced
            | ConsonantManner::Nasal
            | ConsonantManner::LiquidGlide => {
                self.eval_stop_or_sonorant_onset(cons, u, base_nasal, noise_ctx)
            }
        }
    }

    fn eval_fricative_onset(
        &mut self,
        cons: ConsonantArticulation,
        u: f32,
        base_nasal: f32,
        (white, tract_scale, sr): (f32, f32, f32),
    ) -> ConsonantFrame {
        let mut frame = ConsonantFrame::open_vowel(base_nasal);
        match cons.manner {
            ConsonantManner::SibilantAlveolar
            | ConsonantManner::SibilantPostalveolar
            | ConsonantManner::FricativeSoft => {
                if cons.voiced {
                    let win = raised_cosine_trapezoid(u, VOICED_FRIC_EDGE_FRAC);
                    frame.frication_out =
                        self.shape_frication(white, cons, tract_scale, sr) * cons.level * win;
                    let s = smoothstep(u);
                    frame.voiced_gain = 0.42 + 0.58 * s;
                    frame.oral_scale = 0.55 + 0.45 * s;
                    frame.voice_bar_gain = 0.24 * (1.0 - s);
                } else {
                    let win = unvoiced_fricative_envelope(u);
                    frame.frication_out =
                        self.shape_frication(white, cons, tract_scale, sr) * cons.level * win;
                    let voice_in = smoothstep(
                        ((u - UNVOICED_FRIC_VOICE_START) / (1.0 - UNVOICED_FRIC_VOICE_START))
                            .clamp(0.0, 1.0),
                    );
                    frame.voiced_gain = voice_in;
                    frame.oral_scale =
                        UNVOICED_FRIC_ORAL_FLOOR + (1.0 - UNVOICED_FRIC_ORAL_FLOOR) * voice_in;
                    frame.tract_aspirate = 0.04 * libm::sinf(voice_in * PI);
                }
            }
            ConsonantManner::Affricate => {
                if u < 0.26 {
                    self.reset_frication_filters();
                    frame.frication_out = 0.0;
                } else {
                    let bu = ((u - 0.26) / 0.68).clamp(0.0, 1.0);
                    let win = raised_cosine_burst(bu, 0.20, 1.2, 0.28);
                    frame.frication_out =
                        self.shape_frication(white, cons, tract_scale, sr) * cons.level * win;
                }
                let voice_in = smoothstep(((u - 0.82) / 0.18).clamp(0.0, 1.0));
                if cons.voiced {
                    frame.voiced_gain = 0.28 + 0.72 * voice_in;
                    frame.oral_scale = 0.24 + 0.76 * voice_in;
                    frame.voice_bar_gain = 0.28 * (1.0 - voice_in);
                } else {
                    frame.voiced_gain = voice_in;
                    frame.oral_scale = 0.12 + 0.88 * voice_in;
                }
            }
            ConsonantManner::SibilantStopCluster => {
                if u < CLUSTER_SIB_END {
                    let su = (u / CLUSTER_SIB_END) * UNVOICED_FRIC_FALL_END;
                    let shaped = self.shape_frication(white, cons, tract_scale, sr);
                    frame.frication_out = shaped * cons.level * unvoiced_fricative_envelope(su);
                    frame.voiced_gain = 0.0;
                    frame.oral_scale = UNVOICED_FRIC_ORAL_FLOOR;
                } else if u < CLUSTER_CLOSURE_END {
                    self.reset_frication_filters();
                    frame.frication_out = 0.0;
                    frame.voiced_gain = 0.0;
                    frame.oral_scale = 0.08;
                } else {
                    let bu = (u - CLUSTER_CLOSURE_END) / (1.0 - CLUSTER_CLOSURE_END);
                    let shaped = self.shape_frication(white, cons, tract_scale, sr);
                    frame.frication_out = shaped
                        * (cons.level * CLUSTER_BURST_SCALE)
                        * raised_cosine_burst(bu, 0.22, 2.0, 0.30);
                    frame.tract_aspirate = 0.08 * (1.0 - bu);
                    let voice_in = smoothstep(((bu - 0.25) / 0.75).clamp(0.0, 1.0));
                    frame.voiced_gain = voice_in;
                    frame.oral_scale = 0.25 + 0.75 * voice_in;
                }
            }
            // Pure `KLGLOTT88` `AH` `/h/` through 100% open vowel tract (zero fixed oral puff).
            _ => {
                let aspir_env = if u < H_RISE_END {
                    0.5 * (1.0 - libm::cosf((u / H_RISE_END) * PI))
                } else if u <= H_PLATEAU_END {
                    1.0
                } else {
                    let fu = (u - H_PLATEAU_END) / (1.0 - H_PLATEAU_END);
                    H_CARRYOVER_RATIO
                        + (1.0 - H_CARRYOVER_RATIO) * f32::midpoint(1.0, libm::cosf(fu * PI))
                };
                let voice_in =
                    smoothstep(((u - H_VOICE_START) / (1.0 - H_VOICE_START)).clamp(0.0, 1.0));
                frame.tract_aspirate = cons.level * aspir_env;
                frame.frication_out = 0.0;
                frame.voiced_gain = voice_in;
                frame.oral_scale = 1.0 - 0.14 * base_nasal;
                frame.oq_boost = H_ONSET_OQ_BOOST * (1.0 - 0.60 * voice_in);
            }
        }
        frame
    }

    fn eval_stop_or_sonorant_onset(
        &mut self,
        cons: ConsonantArticulation,
        u: f32,
        base_nasal: f32,
        (white, tract_scale, sr): (f32, f32, f32),
    ) -> ConsonantFrame {
        let mut frame = ConsonantFrame::open_vowel(base_nasal);
        match cons.manner {
            ConsonantManner::PlosiveUnvoiced => {
                if u < PLOSIVE_CLOSURE_END {
                    self.reset_frication_filters();
                    frame.voiced_gain = 0.0;
                    frame.oral_scale = 0.06;
                } else if u < PLOSIVE_BURST_END {
                    let bu = (u - PLOSIVE_CLOSURE_END) / (PLOSIVE_BURST_END - PLOSIVE_CLOSURE_END);
                    let burst = raised_cosine_burst(bu, 0.20, 3.0, 0.0);
                    frame.frication_out = self.shape_frication(white, cons, tract_scale, sr)
                        * (cons.level * 1.15)
                        * burst;
                    frame.voiced_gain = 0.0;
                    frame.oral_scale = 0.22;
                } else {
                    let au = (u - PLOSIVE_BURST_END) / (1.0 - PLOSIVE_BURST_END);
                    frame.tract_aspirate = cons.level * 0.55 * libm::sinf(au * PI);
                    frame.frication_out = self.shape_frication(white, cons, tract_scale, sr)
                        * (cons.level * 0.14)
                        * libm::expf(-5.5 * au);
                    let voice_in = smoothstep(
                        ((u - PLOSIVE_VOT_VOICE_START) / (1.0 - PLOSIVE_VOT_VOICE_START))
                            .clamp(0.0, 1.0),
                    );
                    frame.voiced_gain = voice_in;
                    frame.oral_scale = 0.78 + 0.22 * voice_in;
                    frame.oq_boost = 0.06 * (1.0 - voice_in);
                }
            }
            ConsonantManner::PlosiveVoiced => {
                if u < VOICED_STOP_OCCLUSION_END {
                    self.reset_frication_filters();
                    frame.voiced_gain = 0.28;
                    frame.oral_scale = 0.08;
                    frame.voice_bar_gain = 0.40;
                } else {
                    let open = smoothstep(
                        ((u - VOICED_STOP_OCCLUSION_END) / (1.0 - VOICED_STOP_OCCLUSION_END))
                            .clamp(0.0, 1.0),
                    );
                    frame.voiced_gain = 0.28 + 0.72 * open;
                    frame.oral_scale = 0.08 + 0.92 * open;
                    frame.voice_bar_gain = 0.40 * (1.0 - open);
                    if u < VOICED_STOP_BURST_END {
                        let bu = (u - VOICED_STOP_OCCLUSION_END)
                            / (VOICED_STOP_BURST_END - VOICED_STOP_OCCLUSION_END);
                        let burst = raised_cosine_burst(bu, 0.22, 2.6, 0.26);
                        frame.frication_out =
                            self.shape_frication(white, cons, tract_scale, sr) * cons.level * burst;
                    }
                }
            }
            ConsonantManner::Nasal => {
                let open = smoothstep(((u - 0.45) / 0.55).clamp(0.0, 1.0));
                let closure = 1.0 - open;
                frame.voiced_gain = 0.86 + 0.14 * open;
                frame.oral_scale = NASAL_ORAL_FLOOR + (1.0 - NASAL_ORAL_FLOOR) * open;
                frame.nasal_gain = (base_nasal + NASAL_MURMUR_PEAK * closure).min(0.95);
                frame.nasal_pole_hz = cons.place.nasal_pole_hz();
                frame.nasal_upper_pole_hz = cons.place.nasal_upper_pole_hz();
            }
            _ if cons.place == ConsonantPlace::LateralClear => {
                let release = smoothstep(
                    ((u - LATERAL_CLEAR_HOLD_FRAC) / (1.0 - LATERAL_CLEAR_HOLD_FRAC))
                        .clamp(0.0, 1.0),
                );
                frame.voiced_gain = 0.86 + 0.14 * release;
                frame.oral_scale = 0.78 + 0.22 * release;
                frame.f2_scale = LATERAL_CLEAR_F2_SCALE + (1.0 - LATERAL_CLEAR_F2_SCALE) * release;
            }
            _ => {
                let open = smoothstep(u);
                frame.voiced_gain = 0.88 + 0.12 * open;
                frame.oral_scale = 0.76 + 0.24 * open;
            }
        }
        frame
    }

    fn eval_coda(
        &mut self,
        cons: ConsonantArticulation,
        u: f32,
        base_nasal: f32,
        mode: CodaReleaseMode,
        (white, tract_scale, sr): (f32, f32, f32),
    ) -> ConsonantFrame {
        let mut frame = ConsonantFrame::open_vowel(base_nasal);
        match cons.manner {
            ConsonantManner::Nasal => {
                let close = smoothstep((u / 0.42).clamp(0.0, 1.0));
                let tail = 1.0 - 0.22 * smoothstep(((u - 0.72) / 0.28).clamp(0.0, 1.0));
                frame.voiced_gain = (0.94 * tail).clamp(0.0, 1.0);
                frame.oral_scale = 1.0 - (1.0 - NASAL_ORAL_FLOOR) * close;
                frame.nasal_gain = (base_nasal + NASAL_MURMUR_PEAK * close).min(0.96);
                frame.nasal_pole_hz = cons.place.nasal_pole_hz();
                frame.nasal_upper_pole_hz = cons.place.nasal_upper_pole_hz();
            }
            ConsonantManner::Affricate => {
                if u < 0.36 {
                    self.reset_frication_filters();
                    let fade = if mode.entry_voiced {
                        1.0 - smoothstep((u / 0.28).clamp(0.0, 1.0))
                    } else {
                        0.0
                    };
                    frame.voiced_gain = if cons.voiced {
                        0.22 + 0.78 * fade
                    } else {
                        fade
                    };
                    frame.oral_scale = 0.10 + 0.90 * fade;
                    frame.voice_bar_gain = if cons.voiced {
                        0.26 * (1.0 - fade)
                    } else {
                        0.0
                    };
                } else {
                    let ru = ((u - 0.36) / 0.64).clamp(0.0, 1.0);
                    let tap = raised_cosine_burst(ru, 0.20, 1.8, 0.28) * mode.tap_scale;
                    frame.voiced_gain = if cons.voiced { 0.20 * (1.0 - ru) } else { 0.0 };
                    frame.oral_scale = 0.15;
                    frame.voice_bar_gain = if cons.voiced { 0.18 * (1.0 - ru) } else { 0.0 };
                    frame.frication_out =
                        self.shape_frication(white, cons, tract_scale, sr) * cons.level * tap;
                }
            }
            ConsonantManner::SibilantAlveolar
            | ConsonantManner::SibilantPostalveolar
            | ConsonantManner::FricativeSoft => {
                let win = raised_cosine_trapezoid(u, CODA_FRIC_EDGE_FRAC);
                frame.frication_out =
                    self.shape_frication(white, cons, tract_scale, sr) * cons.level * win;
                let fade = if mode.entry_voiced {
                    1.0 - smoothstep((u / 0.44).clamp(0.0, 1.0))
                } else {
                    0.0
                };
                if cons.voiced {
                    frame.voiced_gain = 0.28 + 0.72 * fade;
                    frame.oral_scale = 0.45 + 0.55 * fade;
                    frame.voice_bar_gain = 0.20 * (1.0 - fade);
                } else {
                    frame.voiced_gain = fade;
                    frame.oral_scale =
                        UNVOICED_FRIC_ORAL_FLOOR + (1.0 - UNVOICED_FRIC_ORAL_FLOOR) * fade;
                }
            }
            ConsonantManner::PlosiveUnvoiced | ConsonantManner::SibilantStopCluster => {
                if u < CODA_STOP_CLOSURE_END {
                    self.reset_frication_filters();
                    let fade = if mode.entry_voiced {
                        1.0 - smoothstep((u / CODA_STOP_FADE_END).clamp(0.0, 1.0))
                    } else {
                        0.0
                    };
                    frame.voiced_gain = fade;
                    frame.oral_scale = 0.08 + 0.92 * fade;
                } else {
                    frame.voiced_gain = 0.0;
                    frame.oral_scale = 0.10;
                    if !mode.unreleased_stop && mode.tap_scale > 1.0e-4 {
                        let ru = (u - CODA_STOP_CLOSURE_END) / (1.0 - CODA_STOP_CLOSURE_END);
                        let tap = raised_cosine_burst(ru, 0.22, 3.6, 0.24);
                        frame.frication_out = self.shape_frication(white, cons, tract_scale, sr)
                            * (cons.level * CODA_UNVOICED_TAP_GAIN * mode.tap_scale)
                            * tap;
                    }
                }
            }
            ConsonantManner::PlosiveVoiced => {
                let close = smoothstep((u / CODA_VOICED_STOP_FADE_END).clamp(0.0, 1.0));
                if u < CODA_VOICED_STOP_HOLD_END {
                    self.reset_frication_filters();
                    frame.voiced_gain = 1.0 - 0.88 * close;
                    frame.oral_scale = 1.0 - 0.94 * close;
                    frame.voice_bar_gain = 0.34 * close;
                } else {
                    let ru = (u - CODA_VOICED_STOP_HOLD_END) / (1.0 - CODA_VOICED_STOP_HOLD_END);
                    frame.voiced_gain = 0.12 * (1.0 - 0.5 * ru);
                    frame.oral_scale = 0.06 + 0.18 * (1.0 - ru);
                    frame.voice_bar_gain = 0.22 * (1.0 - ru);
                    if !mode.unreleased_stop && mode.tap_scale > 1.0e-4 {
                        let tap = raised_cosine_burst(ru, 0.22, 3.5, 0.24);
                        frame.frication_out = self.shape_frication(white, cons, tract_scale, sr)
                            * (cons.level * CODA_VOICED_TAP_GAIN * mode.tap_scale)
                            * tap;
                    }
                }
            }
            ConsonantManner::LiquidGlide | ConsonantManner::AspirateGlottal => {
                let close = smoothstep(u);
                frame.voiced_gain = 1.0 - 0.12 * close;
                frame.oral_scale = 1.0 - 0.18 * close;
            }
        }
        frame
    }
}

/// Evaluates post-onset `[ɦ]` breathy carryover (`28 ms`), CC/CCC sonorant glides, and vowel nasal poles.
#[inline]
#[must_use]
fn eval_open_vowel_and_carryover(
    local_sec: f32,
    timing: SyllableSegmentTiming,
    plan: &FormantSyllablePlan,
    base_nasal: f32,
) -> ConsonantFrame {
    let mut f = ConsonantFrame::open_vowel(base_nasal);
    if let Some(on) = plan.onset
        && on.manner == ConsonantManner::AspirateGlottal
        && timing.onset_sec > 0.0
        && local_sec >= timing.onset_sec
        && local_sec < timing.onset_sec + H_CARRYOVER_SEC
    {
        let hu = ((local_sec - timing.onset_sec) / H_CARRYOVER_SEC).clamp(0.0, 1.0);
        let rem = f32::midpoint(1.0, libm::cosf(hu * PI));
        f.tract_aspirate = on.level * H_CARRYOVER_RATIO * rem;
        f.oq_boost = H_CARRYOVER_OQ_BOOST * rem;
    }
    let glide_sec = onset_glide_duration_sec(plan.onset_glide);
    if let Some(glide_place) = plan.onset_glide
        && glide_sec > 0.0
        && local_sec >= timing.onset_sec
        && local_sec < timing.onset_sec + glide_sec
    {
        let gu = ((local_sec - timing.onset_sec) / glide_sec).clamp(0.0, 1.0);
        if glide_place == ConsonantPlace::LateralClear {
            let rel = smoothstep(((gu - 0.50) / 0.50).clamp(0.0, 1.0));
            f.f2_scale = 0.54 + 0.46 * rel;
        } else if matches!(
            glide_place,
            ConsonantPlace::Bilabial | ConsonantPlace::Alveolar
        ) {
            let open = smoothstep(((gu - 0.35) / 0.65).clamp(0.0, 1.0));
            let cl = 1.0 - open;
            f.oral_scale = 0.28 + 0.72 * open;
            f.nasal_gain = (base_nasal + 0.78 * cl).min(0.92);
            f.nasal_pole_hz = glide_place.nasal_pole_hz();
            f.nasal_upper_pole_hz = glide_place.nasal_upper_pole_hz();
        }
    }
    if base_nasal > 1.0e-4
        && let Some(nas_c) = plan.pre_coda.or(plan.coda)
        && nas_c.manner == ConsonantManner::Nasal
    {
        f.nasal_pole_hz = nas_c.place.nasal_pole_hz();
        f.nasal_upper_pole_hz = nas_c.place.nasal_upper_pole_hz();
    }
    f
}

/// Smooth `C^1` Hermite step `3x^2 - 2x^3` on `[0.0, 1.0]`.
#[inline]
#[must_use]
pub(super) const fn smoothstep(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// DRY `C^1`-continuous burst envelope shared across all onset/coda plosives, clusters, and affricates.
#[inline]
#[must_use]
fn raised_cosine_burst(u: f32, attack_frac: f32, decay_rate: f32, tail_frac: f32) -> f32 {
    let t = u.clamp(0.0, 1.0);
    let atk = attack_frac.clamp(0.04, 0.50);
    let rise = if t < atk {
        0.5 * (1.0 - libm::cosf((t / atk) * PI))
    } else {
        1.0
    };
    let decay = libm::expf(-decay_rate * (t - atk).max(0.0));
    let tail = if tail_frac > 1.0e-4 {
        let tail_start = (1.0 - tail_frac).clamp(atk, 0.99);
        1.0 - smoothstep(((t - tail_start) / (1.0 - tail_start).max(1.0e-4)).clamp(0.0, 1.0))
    } else {
        1.0
    };
    rise * decay * tail
}

/// Soft asymmetric envelope for unvoiced fricatives (`0.34` rise, `0.34..0.76` hold, `0.76..0.92` fall).
#[inline]
#[must_use]
fn unvoiced_fricative_envelope(u: f32) -> f32 {
    let t = u.clamp(0.0, 1.0);
    if t < UNVOICED_FRIC_RISE_END {
        0.5 * (1.0 - libm::cosf((t / UNVOICED_FRIC_RISE_END) * PI))
    } else if t <= UNVOICED_FRIC_PLATEAU_END {
        1.0
    } else if t < UNVOICED_FRIC_FALL_END {
        let f_u =
            (t - UNVOICED_FRIC_PLATEAU_END) / (UNVOICED_FRIC_FALL_END - UNVOICED_FRIC_PLATEAU_END);
        f32::midpoint(1.0, libm::cosf(f_u * PI))
    } else {
        0.0
    }
}

/// Raised-cosine attack + sustain + release window for click-free fricatives.
#[inline]
#[must_use]
fn raised_cosine_trapezoid(u: f32, edge_frac: f32) -> f32 {
    let t = u.clamp(0.0, 1.0);
    let e = edge_frac.clamp(0.05, 0.49);
    if t < e {
        0.5 * (1.0 - libm::cosf((t / e) * PI))
    } else if t > 1.0 - e {
        0.5 * (1.0 - libm::cosf(((1.0 - t) / e) * PI))
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests;
