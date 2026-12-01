//! Coarticulated Neural-Source-Filter (NSF) harmonic-plus-noise singing engine (`model: #flm_rvq`).
//!
//! Combines 8-band Bark-scale neural RVQ spectral-envelope conditioning with dual-language
//! Japanese (`CV`/`CjV`/`N`/`Q`) & English 5-formant + pole-zero nasal + singer's-formant
//! vocal-tract synthesis, Sundberg soprano `F1` tracking, `R_d` velocity-adaptive Fant-LF glottal
//! excitation, glottal-modulated aspiration noise, and Saitou-Unoki-Akagi F0 dynamics.

use alloc::vec::Vec;
use core::f32::consts::{PI, TAU};

use super::super::{
    CascadeResonator, FormantResonator, VoicePreset, VoiceSynthConfig,
    sung_syllables::{
        eval_fant_lf_glottal, is_pure_vowel_symbol,
        japanese_mora::{
            JapaneseCoda, JapaneseMora, JapaneseOnset, JapaneseVowel, parse_japanese_mora,
        },
        phonology::{
            ConsonantArticulation, ConsonantManner, ConsonantPlace, FiveFormantTarget,
            NUM_TRACT_FORMANTS, SyllablePhonology, analyze_syllable_phonology,
            resolve_named_five_formants,
        },
        zero_phase_one_pole_lp,
    },
};
use crate::fast_math::ext::MissingFloatExt;

pub(super) const NUM_BARK_BANDS: usize = 8;
const BARK_EDGES_HZ: [f32; NUM_BARK_BANDS - 1] =
    [260.0, 520.0, 880.0, 1_380.0, 2_050.0, 2_980.0, 4_350.0];
const BARK_ENV_LP_HZ: f32 = 34.0;
const DEFAULT_BARK_WEIGHT: f32 = 0.353_553_38;

const MAX_VIBRATO_ST: f32 = 2.0;
const VIBRATO_DELAY_SEC: f32 = 0.130;
const VIBRATO_BLOOM_SEC: f32 = 0.150;
const VIBRATO_MIN_NOTE_SEC: f32 = 0.190;
const SCOOP_MAX_ST: f32 = 0.20;
const SCOOP_DUR_SEC: f32 = 0.036;
const SCOOP_MIN_NOTE_SEC: f32 = 0.220;
const OVERSHOOT_MAX_ST: f32 = 0.12;
const MIN_F0_HZ: f32 = 50.0;
const MAX_F0_HZ: f32 = 1_200.0;

const SINGERS_FORMANT_HZ: f32 = 3_050.0;
const SINGERS_FORMANT_BW_HZ: f32 = 460.0;
/// Klatt (1980) alternating parallel-branch polarity cancelling out-of-band skirt buildup.
const KLATT_PARALLEL_POLARITY: [f32; NUM_TRACT_FORMANTS] = [1.0, -1.0, 1.0, -1.0, 1.0];
/// Glottal-aspiration drive routing `/h/` (`AspirateGlottal`) through the coarticulated vowel tract.
const GLOTTAL_ASPIRATE_TRACT_DRIVE: f32 = 2.4;
/// Gentle intra-note breathy-to-modal glottal attack settling window (`32 ms`).
const OQ_ONSET_SETTLE_SEC: f32 = 0.032;
/// Gentle intra-note phrase-tail glottal abduction relaxation window (`55 ms`).
const OQ_TAIL_RELAX_SEC: f32 = 0.055;
/// Peak open-quotient relaxation at non-legato note onset (`+0.035`).
const OQ_ONSET_RELAX_DELTA: f32 = 0.035;
/// Peak open-quotient relaxation at non-continuous note tail (`+0.045`).
const OQ_TAIL_RELAX_DELTA: f32 = 0.045;
const MIN_GLOTTAL_OQ: f32 = 0.44;
const MAX_GLOTTAL_OQ: f32 = 0.78;
const MIN_GLOTTAL_TAU: f32 = 0.10;
const MAX_GLOTTAL_TAU: f32 = 0.52;
const NASAL_POLE_BW_HZ: f32 = 74.0;
const NASAL_ZERO_HZ: f32 = 920.0;
const NASAL_ZERO_BW_HZ: f32 = 165.0;
const NASAL_UPPER_HZ: f32 = 2_140.0;
const PALATAL_ONGLIDE_SEC: f32 = 0.038;
const CV_LOCUS_SEC: f32 = 0.036;
const VC_LOCUS_SEC: f32 = 0.034;
const TRACT_TAU_SEC: f32 = 0.012;
const CHOIR_VOICES: usize = 4;
const CHOIR_DETUNE_CENTS: [f32; CHOIR_VOICES] = [-4.2, 4.2, -1.8, 1.8];
const CHOIR_PANS: [f32; CHOIR_VOICES] = [-0.46, 0.46, -0.18, 0.18];
const SOFT_LIMIT_KNEE: f32 = 0.88;
const SOFT_LIMIT_CEIL: f32 = 0.98;
const LFSR_SEED: u32 = 0x51A7_E0F5;

const JP_VOWEL_A: FiveFormantTarget = FiveFormantTarget::new(
    [740.0, 1_240.0, 2_580.0, 3_420.0, 4_120.0],
    [76.0, 96.0, 148.0, 185.0, 240.0],
    [0.44, 0.35, 0.19, 0.13, 0.06],
    0.0,
);
const JP_VOWEL_I: FiveFormantTarget = FiveFormantTarget::new(
    [290.0, 2_320.0, 3_080.0, 3_580.0, 4_240.0],
    [56.0, 92.0, 142.0, 180.0, 235.0],
    [0.34, 0.46, 0.32, 0.18, 0.08],
    0.0,
);
/// Standard Japanese compressed unrounded `/ɯ/` (distinctly higher `F2` than rounded `/o/`).
const JP_VOWEL_U: FiveFormantTarget = FiveFormantTarget::new(
    [335.0, 1_320.0, 2_390.0, 3_360.0, 4_020.0],
    [62.0, 90.0, 144.0, 185.0, 240.0],
    [0.40, 0.34, 0.17, 0.12, 0.05],
    0.0,
);
const JP_VOWEL_E: FiveFormantTarget = FiveFormantTarget::new(
    [495.0, 1_920.0, 2_580.0, 3_440.0, 4_100.0],
    [68.0, 96.0, 148.0, 185.0, 242.0],
    [0.39, 0.38, 0.24, 0.14, 0.06],
    0.0,
);
const JP_VOWEL_O: FiveFormantTarget = FiveFormantTarget::new(
    [465.0, 880.0, 2_380.0, 3_320.0, 3_960.0],
    [66.0, 84.0, 146.0, 185.0, 245.0],
    [0.46, 0.26, 0.11, 0.08, 0.04],
    0.0,
);

#[must_use]
const fn japanese_vowel_target(vowel: JapaneseVowel, nasal: f32) -> FiveFormantTarget {
    let mut t = match vowel {
        JapaneseVowel::A => JP_VOWEL_A,
        JapaneseVowel::I => JP_VOWEL_I,
        JapaneseVowel::U => JP_VOWEL_U,
        JapaneseVowel::E => JP_VOWEL_E,
        JapaneseVowel::O => JP_VOWEL_O,
    };
    t.nasal_coupling = nasal;
    t
}

#[must_use]
fn japanese_onset_articulation(onset: JapaneseOnset) -> Option<ConsonantArticulation> {
    let mk = |manner, place, voiced, nom, f1, f2, bw, lvl| ConsonantArticulation {
        manner,
        place,
        voiced,
        nominal_sec: nom,
        max_note_frac: 0.15,
        primary_freq_hz: f1,
        secondary_freq_hz: f2,
        bandwidth_hz: bw,
        level: lvl,
    };
    match onset {
        JapaneseOnset::None => None,
        JapaneseOnset::K => Some(mk(
            ConsonantManner::PlosiveUnvoiced,
            ConsonantPlace::Velar,
            false,
            0.032,
            2_050.0,
            3_500.0,
            900.0,
            0.13,
        )),
        JapaneseOnset::G => Some(mk(
            ConsonantManner::PlosiveVoiced,
            ConsonantPlace::Velar,
            true,
            0.026,
            1_700.0,
            2_900.0,
            850.0,
            0.08,
        )),
        JapaneseOnset::S => Some(mk(
            ConsonantManner::SibilantAlveolar,
            ConsonantPlace::Alveolar,
            false,
            0.042,
            5_600.0,
            7_500.0,
            1_300.0,
            0.16,
        )),
        JapaneseOnset::Z => Some(mk(
            ConsonantManner::SibilantAlveolar,
            ConsonantPlace::Alveolar,
            true,
            0.034,
            5_200.0,
            7_000.0,
            1_250.0,
            0.12,
        )),
        JapaneseOnset::Sh => Some(mk(
            ConsonantManner::SibilantPostalveolar,
            ConsonantPlace::Palatal,
            false,
            0.044,
            3_100.0,
            4_800.0,
            950.0,
            0.16,
        )),
        JapaneseOnset::J => Some(mk(
            ConsonantManner::Affricate,
            ConsonantPlace::Palatal,
            true,
            0.034,
            2_950.0,
            4_400.0,
            920.0,
            0.12,
        )),
        JapaneseOnset::T => Some(mk(
            ConsonantManner::PlosiveUnvoiced,
            ConsonantPlace::Alveolar,
            false,
            0.030,
            3_500.0,
            5_200.0,
            950.0,
            0.13,
        )),
        JapaneseOnset::D => Some(mk(
            ConsonantManner::PlosiveVoiced,
            ConsonantPlace::Alveolar,
            true,
            0.024,
            2_650.0,
            4_100.0,
            880.0,
            0.08,
        )),
        JapaneseOnset::Ch => Some(mk(
            ConsonantManner::Affricate,
            ConsonantPlace::Palatal,
            false,
            0.040,
            3_200.0,
            4_900.0,
            960.0,
            0.16,
        )),
        JapaneseOnset::Ts => Some(mk(
            ConsonantManner::Affricate,
            ConsonantPlace::Alveolar,
            false,
            0.040,
            5_400.0,
            7_200.0,
            1_200.0,
            0.16,
        )),
        JapaneseOnset::N => Some(mk(
            ConsonantManner::Nasal,
            ConsonantPlace::Alveolar,
            true,
            0.032,
            280.0,
            1_750.0,
            120.0,
            0.05,
        )),
        JapaneseOnset::M => Some(mk(
            ConsonantManner::Nasal,
            ConsonantPlace::Bilabial,
            true,
            0.034,
            262.0,
            950.0,
            120.0,
            0.05,
        )),
        JapaneseOnset::H => Some(mk(
            ConsonantManner::AspirateGlottal,
            ConsonantPlace::Glottal,
            false,
            0.036,
            1_850.0,
            3_450.0,
            1_100.0,
            0.13,
        )),
        JapaneseOnset::F | JapaneseOnset::V => Some(mk(
            ConsonantManner::FricativeSoft,
            ConsonantPlace::Bilabial,
            onset == JapaneseOnset::V,
            0.036,
            1_950.0,
            3_800.0,
            1_350.0,
            0.11,
        )),
        JapaneseOnset::B => Some(mk(
            ConsonantManner::PlosiveVoiced,
            ConsonantPlace::Bilabial,
            true,
            0.024,
            980.0,
            2_100.0,
            750.0,
            0.08,
        )),
        JapaneseOnset::P => Some(mk(
            ConsonantManner::PlosiveUnvoiced,
            ConsonantPlace::Bilabial,
            false,
            0.030,
            1_150.0,
            2_450.0,
            820.0,
            0.12,
        )),
        // Japanese alveolar flap `/ɾ/`: crisp 22 ms alveolar tap (not retroflex `/ɹ/`).
        JapaneseOnset::R => Some(mk(
            ConsonantManner::LiquidGlide,
            ConsonantPlace::Alveolar,
            true,
            0.022,
            1_650.0,
            2_350.0,
            600.0,
            0.05,
        )),
        JapaneseOnset::Y => Some(mk(
            ConsonantManner::LiquidGlide,
            ConsonantPlace::Palatal,
            true,
            0.030,
            2_250.0,
            3_000.0,
            500.0,
            0.04,
        )),
        JapaneseOnset::W => Some(mk(
            ConsonantManner::LiquidGlide,
            ConsonantPlace::Bilabial,
            true,
            0.030,
            820.0,
            2_250.0,
            500.0,
            0.04,
        )),
    }
}

#[derive(Clone, Copy)]
pub(super) struct NsfSyllablePlan {
    pub phon: SyllablePhonology,
    pub palatal_onglide: bool,
    pub moraic_nasal_only: bool,
    pub has_sokuon_coda: bool,
}

#[must_use]
pub(super) fn build_nsf_syllable_plan(
    syllable_text: &str,
    next_text: Option<&str>,
    vowel_hint: Option<&str>,
    is_japanese_phrase: bool,
) -> NsfSyllablePlan {
    let lower = syllable_text.trim().to_ascii_lowercase();
    if lower.is_empty() || lower == "_" || is_pure_vowel_symbol(&lower) {
        let tag = if is_pure_vowel_symbol(&lower) {
            lower.as_str()
        } else {
            vowel_hint.unwrap_or("aah")
        };
        return NsfSyllablePlan {
            phon: SyllablePhonology {
                onset: None,
                nucleus: resolve_named_five_formants(tag),
                offglide: None,
                coda: None,
            },
            palatal_onglide: false,
            moraic_nasal_only: false,
            has_sokuon_coda: false,
        };
    }
    if is_japanese_phrase && let Some(mora) = parse_japanese_mora(&lower, next_text) {
        return plan_from_japanese_mora(mora);
    }
    NsfSyllablePlan {
        phon: analyze_syllable_phonology(&lower),
        palatal_onglide: false,
        moraic_nasal_only: false,
        has_sokuon_coda: false,
    }
}

#[must_use]
fn plan_from_japanese_mora(mora: JapaneseMora) -> NsfSyllablePlan {
    let has_nasal = matches!(mora.coda, JapaneseCoda::MoraicNasal);
    let has_sokuon = matches!(mora.coda, JapaneseCoda::GeminateStop(_));
    let Some(v) = mora.vowel else {
        let mut n_target = japanese_vowel_target(JapaneseVowel::U, 0.55);
        n_target.freqs_hz[0] = 285.0;
        return NsfSyllablePlan {
            phon: SyllablePhonology {
                onset: None,
                nucleus: n_target,
                offglide: None,
                coda: None,
            },
            palatal_onglide: false,
            moraic_nasal_only: true,
            has_sokuon_coda: false,
        };
    };
    let nasal_coda = has_nasal.then_some(ConsonantArticulation {
        manner: ConsonantManner::Nasal,
        place: ConsonantPlace::Velar,
        voiced: true,
        nominal_sec: 0.055,
        max_note_frac: 0.22,
        primary_freq_hz: 282.0,
        secondary_freq_hz: 1_450.0,
        bandwidth_hz: 110.0,
        level: 0.04,
    });
    NsfSyllablePlan {
        phon: SyllablePhonology {
            onset: japanese_onset_articulation(mora.onset),
            nucleus: japanese_vowel_target(v, if has_nasal { 0.30 } else { 0.0 }),
            offglide: None,
            coda: nasal_coda,
        },
        palatal_onglide: mora.palatalized,
        moraic_nasal_only: false,
        has_sokuon_coda: has_sokuon,
    }
}

#[must_use]
fn zero_phase_three_pole_lp(signal: &[f32], cutoff_hz: f32, sr: f32) -> Vec<f32> {
    let pass1 = zero_phase_one_pole_lp(signal, cutoff_hz, sr);
    let pass2 = zero_phase_one_pole_lp(&pass1, cutoff_hz, sr);
    zero_phase_one_pole_lp(&pass2, cutoff_hz, sr)
}

#[must_use]
pub(super) fn extract_eight_band_bark_gains(
    neural_pcm: &[f32],
    neural_sr: f32,
    dst_frames: usize,
) -> Vec<[f32; NUM_BARK_BANDS]> {
    let n = neural_pcm.len();
    if n == 0 || dst_frames == 0 {
        return alloc::vec![[DEFAULT_BARK_WEIGHT; NUM_BARK_BANDS]; dst_frames];
    }
    let sr = neural_sr.max(8_000.0);
    let mut lps: Vec<Vec<f32>> = Vec::with_capacity(BARK_EDGES_HZ.len());
    for &fc in &BARK_EDGES_HZ {
        lps.push(zero_phase_three_pole_lp(neural_pcm, fc.min(0.45 * sr), sr));
    }
    let mut envs: Vec<Vec<f32>> = Vec::with_capacity(NUM_BARK_BANDS);
    for b in 0..NUM_BARK_BANDS {
        let abs_band: Vec<f32> = (0..n)
            .map(|i| {
                let hi = if b < BARK_EDGES_HZ.len() {
                    lps[b][i]
                } else {
                    neural_pcm[i]
                };
                let lo = if b == 0 { 0.0 } else { lps[b - 1][i] };
                (hi - lo).abs()
            })
            .collect();
        envs.push(zero_phase_one_pole_lp(&abs_band, BARK_ENV_LP_HZ, sr));
    }
    let last = n - 1;
    let mut out = Vec::with_capacity(dst_frames);
    for di in 0..dst_frames {
        let u = if dst_frames > 1 {
            (di as f32) / ((dst_frames - 1) as f32)
        } else {
            0.0
        };
        let pos = u * (last as f32);
        let idx = (pos as usize).min(last);
        let frac = pos - (idx as f32);
        let nxt = (idx + 1).min(last);
        let mut g = [0.0_f32; NUM_BARK_BANDS];
        let mut sq = 0.0_f32;
        for (b, slot) in g.iter_mut().enumerate() {
            let v = envs[b][idx] + frac * (envs[b][nxt] - envs[b][idx]);
            *slot = v;
            sq += v * v;
        }
        let inv = 1.0 / libm::sqrtf(sq).max(1.0e-5);
        for slot in &mut g {
            *slot *= inv;
        }
        out.push(g);
    }
    out
}

/// Second-order pole-zero anti-resonator modeling oral-nasal coupling zero around `~920 Hz`.
#[derive(Clone, Copy, Default)]
struct AntiResonator {
    x1: f32,
    x2: f32,
}

impl AntiResonator {
    #[inline]
    fn process(&mut self, x: f32, zero_hz: f32, bw_hz: f32, depth: f32, sr: f32) -> f32 {
        let r = libm::expf(-PI * bw_hz.clamp(40.0, 600.0) / sr);
        let omega = TAU * zero_hz.clamp(200.0, 0.42 * sr) / sr;
        let b1 = -2.0 * r * libm::cosf(omega);
        let b2 = r * r;
        let norm = 1.0 / (1.0 + b1.abs() + b2).max(1.0);
        let notched = (x + b1 * self.x1 + b2 * self.x2) * norm;
        self.x2 = self.x1;
        self.x1 = x;
        x + depth.clamp(0.0, 0.75) * (notched - x)
    }
}

pub(super) struct NsfSingerState {
    phase: f32,
    choir_phases: [f32; CHOIR_VOICES],
    lfsr: u32,
    casc: [CascadeResonator; NUM_TRACT_FORMANTS],
    par: [FormantResonator; NUM_TRACT_FORMANTS],
    singer_res: FormantResonator,
    chest_res: FormantResonator,
    nasal_lo: FormantResonator,
    nasal_hi: FormantResonator,
    nasal_zero: AntiResonator,
    cons_res_a: FormantResonator,
    cons_res_b: FormantResonator,
    air_lp: f32,
    glottal_prev: f32,
    freqs_s: [f32; NUM_TRACT_FORMANTS],
    prev_vel: f32,
}

impl NsfSingerState {
    #[must_use]
    pub(super) fn new(init: FiveFormantTarget, tract_scale: f32) -> Self {
        let mut freqs_s = init.freqs_hz;
        for f in &mut freqs_s {
            *f *= tract_scale;
        }
        Self {
            phase: 0.0,
            choir_phases: [0.0, 0.27, 0.53, 0.79],
            lfsr: LFSR_SEED,
            casc: [CascadeResonator::default(); NUM_TRACT_FORMANTS],
            par: [FormantResonator::default(); NUM_TRACT_FORMANTS],
            singer_res: FormantResonator::default(),
            chest_res: FormantResonator::default(),
            nasal_lo: FormantResonator::default(),
            nasal_hi: FormantResonator::default(),
            nasal_zero: AntiResonator::default(),
            cons_res_a: FormantResonator::default(),
            cons_res_b: FormantResonator::default(),
            air_lp: 0.0,
            glottal_prev: 0.0,
            freqs_s,
            prev_vel: 0.9,
        }
    }

    #[inline]
    fn next_white(&mut self) -> f32 {
        self.lfsr ^= self.lfsr << 13;
        self.lfsr ^= self.lfsr >> 17;
        self.lfsr ^= self.lfsr << 5;
        (self.lfsr as f32 / (u32::MAX as f32)) * 2.0 - 1.0
    }
}

#[must_use]
pub(super) fn compute_neural_brightness_drive(neural_pcm: &[f32], neural_sr: f32) -> f32 {
    if neural_pcm.len() < 2 {
        return 1.0;
    }
    let sr = neural_sr.max(8_000.0);
    let mut e_sig = 0.0_f64;
    let mut e_diff = 0.0_f64;
    let mut prev = f64::from(neural_pcm[0]);
    e_sig += prev * prev;
    for &s in &neural_pcm[1..] {
        let cur = f64::from(s);
        let d = cur - prev;
        e_sig += cur * cur;
        e_diff += d * d;
        prev = cur;
    }
    if e_sig <= 1.0e-12 {
        return 1.0;
    }
    let centroid_hz = ((e_diff / e_sig).sqrt() as f32) * (sr / TAU);
    // Maps ~300 Hz warm chest codebooks -> ~0.35, ~950 Hz balanced speech -> ~1.0,
    // and >= 1,500 Hz bright singer-formant codebooks -> ~1.85..2.30.
    (0.12 + (centroid_hz / 1_050.0) * 1.15).clamp(0.28, 2.35)
}

pub(super) struct NsfNoteContext<'a> {
    pub plan: NsfSyllablePlan,
    pub bark_gains: &'a [[f32; NUM_BARK_BANDS]],
    pub neural_brightness: f32,
    pub start_frame: usize,
    pub end_frame: usize,
    pub start_hz: f32,
    pub target_hz: f32,
    pub glide_dur_sec: f32,
    pub dur_sec: f32,
    pub velocity: f32,
    pub is_melisma: bool,
    pub is_legato_in: bool,
    pub next_is_continuous: bool,
}

#[inline]
#[must_use]
fn smoothstep01(x: f32) -> f32 {
    let u = x.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

#[inline]
#[must_use]
fn soft_limit(sample: f32) -> f32 {
    const HEAD: f32 = SOFT_LIMIT_CEIL - SOFT_LIMIT_KNEE;
    if !sample.is_finite() {
        return 0.0;
    }
    let a = sample.abs();
    if a <= SOFT_LIMIT_KNEE {
        sample
    } else {
        libm::copysignf(
            SOFT_LIMIT_KNEE + HEAD * libm::tanhf((a - SOFT_LIMIT_KNEE) / HEAD),
            sample,
        )
    }
}

/// Saitou-Unoki-Akagi F0 contour: S-curve portamento + bounded leap overshoot + gentle onset
/// scoop + progressive raised-cosine vibrato bloom (`0..=2.0 st`).
#[inline]
#[must_use]
fn compute_saitou_f0(ctx: &NsfNoteContext<'_>, local_sec: f32, vibrato_st: f32) -> f32 {
    let expressive = vibrato_st > 0.015;
    let mut hz = if ctx.glide_dur_sec > 1.0e-4 && local_sec < ctx.glide_dur_sec {
        let u = (local_sec / ctx.glide_dur_sec).clamp(0.0, 1.0);
        let s = 0.5 * (1.0 - libm::cosf(u * PI));
        ctx.start_hz * libm::powf(ctx.target_hz / ctx.start_hz.max(20.0), s)
    } else {
        ctx.target_hz
    };
    if expressive && ctx.glide_dur_sec > 1.0e-4 {
        let leap_st = 12.0 * libm::log2f(ctx.target_hz / ctx.start_hz.max(20.0));
        let post = local_sec - ctx.glide_dur_sec;
        if leap_st.abs() >= 3.0 && (0.0..0.045).contains(&post) {
            let over_st = leap_st.signum()
                * OVERSHOOT_MAX_ST
                * (leap_st.abs() / 12.0).min(1.0)
                * libm::sinf((post / 0.045) * PI);
            hz *= crate::fast_math::semitone_ratio(over_st);
        }
    } else if expressive
        && !ctx.is_legato_in
        && ctx.dur_sec >= SCOOP_MIN_NOTE_SEC
        && local_sec < SCOOP_DUR_SEC
    {
        let u = local_sec / SCOOP_DUR_SEC;
        let scoop = -SCOOP_MAX_ST * 0.5 * (1.0 + libm::cosf(u * PI));
        hz *= crate::fast_math::semitone_ratio(scoop);
    }
    let vib_env = if vibrato_st > 1.0e-5
        && ctx.dur_sec >= VIBRATO_MIN_NOTE_SEC
        && local_sec > VIBRATO_DELAY_SEC
    {
        let u = ((local_sec - VIBRATO_DELAY_SEC) / VIBRATO_BLOOM_SEC).clamp(0.0, 1.0);
        0.5 * (1.0 - libm::cosf(u * PI))
    } else {
        0.0
    };
    let vib_st = vibrato_st * vib_env * libm::sinf(TAU * 5.5 * (local_sec - VIBRATO_DELAY_SEC));
    (hz * crate::fast_math::semitone_ratio(vib_st)).clamp(MIN_F0_HZ, MAX_F0_HZ)
}

/// Fant `R_d` (0.55 pressed forte .. 1.95 soft breathy piano) mapped to `(O_q, return_tau, bright)`.
#[inline]
#[must_use]
fn fant_rd_glottal_params(voice: VoicePreset, f0_hz: f32, vel: f32, sr: f32) -> (f32, f32, f32) {
    let base_rd = match voice {
        VoicePreset::Shimmer => 1.12,
        VoicePreset::Choir => 1.35,
        VoicePreset::Onyx | VoicePreset::Echo => 0.88,
        VoicePreset::Robot => 0.80,
        VoicePreset::Nova | VoicePreset::Fable => 1.00,
    };
    let high_reg = ((f0_hz - 280.0) / 520.0).clamp(0.0, 1.0);
    let rd = (base_rd + 0.92 * (1.0 - vel) - 0.28 * vel + 0.22 * high_reg).clamp(0.55, 2.10);
    let oq = (0.38 + 0.19 * rd).clamp(0.44, 0.75);
    let min_tau = (2.2 * f0_hz) / (sr * (1.0 - oq)).max(1.0);
    let tau = (0.07 + 0.19 * rd).max(min_tau).clamp(0.10, 0.52);
    let brilliance = ((1.95 - rd) / 1.35).clamp(0.08, 1.25);
    (oq, tau, brilliance)
}

pub(super) fn render_nsf_syllable(
    config: &VoiceSynthConfig,
    ctx: &NsfNoteContext<'_>,
    sr: f32,
    tract_scale: f32,
    state: &mut NsfSingerState,
    (left, right): (&mut [f32], &mut [f32]),
) {
    let breath = config
        .breathiness_override
        .unwrap_or(config.breathiness)
        .clamp(0.0, 0.35);
    let vibrato_st = if config.vibrato_depth.is_finite() {
        config.vibrato_depth.clamp(0.0, MAX_VIBRATO_ST)
    } else {
        0.0
    };
    let tract_alpha = (1.0 - libm::expf(-1.0 / (TRACT_TAU_SEC * sr))).clamp(0.0003, 0.28);
    let onset = (!ctx.is_melisma).then_some(ctx.plan.phon.onset).flatten();
    let coda = ctx.plan.phon.coda;
    let onset_sec = onset.map_or(0.0, |c| c.nominal_sec.min(ctx.dur_sec * c.max_note_frac));
    let coda_sec = coda.map_or(0.0, |c| c.nominal_sec.min(ctx.dur_sec * c.max_note_frac));
    let coda_start = (ctx.dur_sec - coda_sec - 0.006).max(onset_sec + 0.025);
    let target_vel = ctx.velocity.clamp(0.15, 1.0);
    let start_vel = if ctx.is_legato_in {
        state.prev_vel
    } else {
        target_vel
    };
    let is_choir = config.voice == VoicePreset::Choir;
    let atk_floor = if ctx.is_legato_in { 0.82 } else { 0.0 };
    let rel_floor = if ctx.next_is_continuous && !ctx.plan.has_sokuon_coda {
        0.82
    } else {
        0.0
    };
    let atk_sec = 0.012_f32.min(ctx.dur_sec * 0.14);
    let rel_sec = 0.016_f32.min(ctx.dur_sec * 0.16);

    for frame_idx in ctx.start_frame..ctx.end_frame {
        let li = frame_idx - ctx.start_frame;
        let t = (li as f32) / sr;
        let vel = if t < 0.010 {
            start_vel + (target_vel - start_vel) * smoothstep01(t / 0.010)
        } else {
            target_vel
        };
        state.prev_vel = vel;
        let inst_f0 = compute_saitou_f0(ctx, t, vibrato_st);

        // Coarticulated 5-formant trajectory (CV locus + palatal CjV onglide + diphthong + VC).
        let v_end = ctx.plan.phon.offglide.unwrap_or(ctx.plan.phon.nucleus);
        let v_u = ((t - onset_sec) / (coda_start - onset_sec).max(0.02)).clamp(0.0, 1.0);
        let dip_t = if ctx.plan.phon.offglide.is_some() && v_u > 0.62 {
            smoothstep01((v_u - 0.62) / 0.38)
        } else {
            0.0
        };
        let mut post = ctx.plan.phon.nucleus.lerp(v_end, dip_t);
        if ctx.plan.palatal_onglide && t < onset_sec + PALATAL_ONGLIDE_SEC {
            let pw = 1.0 - smoothstep01(((t - onset_sec).max(0.0)) / PALATAL_ONGLIDE_SEC);
            post = post.lerp(JP_VOWEL_I, 0.72 * pw);
        }
        if let Some(on) = onset
            && t < onset_sec + CV_LOCUS_SEC
        {
            let loc = on.place.locus_f123(ctx.plan.phon.nucleus);
            let w = 0.72 * (1.0 - smoothstep01(((t - onset_sec).max(0.0)) / CV_LOCUS_SEC));
            for (dst, &loc_f) in post.freqs_hz.iter_mut().zip(&loc) {
                *dst += w * (loc_f - *dst);
            }
        }
        if let Some(co) = coda
            && coda_sec > 0.0
            && t > coda_start - VC_LOCUS_SEC
        {
            let loc = co.place.locus_f123(v_end);
            let w = 0.55 * smoothstep01((t - (coda_start - VC_LOCUS_SEC)) / VC_LOCUS_SEC);
            for (dst, &loc_f) in post.freqs_hz.iter_mut().zip(&loc) {
                *dst += w * (loc_f - *dst);
            }
        }
        for (sm, &tf) in state.freqs_s.iter_mut().zip(&post.freqs_hz) {
            *sm += tract_alpha * (tf * tract_scale - *sm);
        }

        let white = state.next_white();
        let mut glottal_aspir_on = 0.0_f32;
        let (mut voiced_g, mut fric, mut nasal_g) = (
            1.0_f32,
            0.0_f32,
            if ctx.plan.moraic_nasal_only {
                0.78
            } else {
                post.nasal_coupling
            },
        );
        if let Some(on) = onset
            && t < onset_sec
            && onset_sec > 1.0e-4
        {
            let u = t / onset_sec;
            let env = libm::sinf(u * PI);
            match on.manner {
                ConsonantManner::Nasal => {
                    nasal_g = nasal_g.max(0.65 * env);
                }
                ConsonantManner::AspirateGlottal => {
                    glottal_aspir_on = on.level * GLOTTAL_ASPIRATE_TRACT_DRIVE * env;
                }
                _ => {
                    let a =
                        state
                            .cons_res_a
                            .process(white, on.primary_freq_hz, on.bandwidth_hz, sr);
                    let b = state.cons_res_b.process(
                        white,
                        on.secondary_freq_hz,
                        on.bandwidth_hz * 1.2,
                        sr,
                    );
                    fric = (0.65 * a + 0.35 * b) * on.level * env;
                }
            }
            if !on.voiced {
                voiced_g = u * u;
            }
        } else if let Some(co) = coda
            && t >= coda_start
            && coda_sec > 1.0e-4
        {
            let u = ((t - coda_start) / coda_sec).clamp(0.0, 1.0);
            let env = libm::sinf(u * PI);
            match co.manner {
                ConsonantManner::Nasal => {
                    nasal_g = nasal_g.max(0.72 * env);
                }
                ConsonantManner::AspirateGlottal => {
                    glottal_aspir_on = co.level * (0.8 * GLOTTAL_ASPIRATE_TRACT_DRIVE) * env;
                }
                _ => {
                    fric = state
                        .cons_res_a
                        .process(white, co.primary_freq_hz, co.bandwidth_hz, sr)
                        * co.level
                        * 0.8
                        * env;
                    if !co.voiced {
                        voiced_g = 0.35;
                    }
                }
            }
        }

        let atk = if t < atk_sec && atk_sec > 1.0e-5 {
            atk_floor + (1.0 - atk_floor) * 0.5 * (1.0 - libm::cosf((t / atk_sec) * PI))
        } else {
            1.0
        };
        let rel = if t > ctx.dur_sec - rel_sec && rel_sec > 1.0e-5 {
            let rem = ((ctx.dur_sec - t) / rel_sec).clamp(0.0, 1.0);
            rel_floor + (1.0 - rel_floor) * 0.5 * (1.0 - libm::cosf(rem * PI))
        } else {
            1.0
        };
        let amp = atk * rel * (0.28 + 0.72 * vel);

        let bark = ctx
            .bark_gains
            .get(li)
            .copied()
            .unwrap_or([DEFAULT_BARK_WEIGHT; NUM_BARK_BANDS]);
        let bark_sum = bark.iter().copied().sum::<f32>().max(1.0e-4);
        let bark_hi = bark[3] + bark[4] + bark[5] + bark[6] + bark[7];
        let neural_hi_share = (bark_hi / bark_sum).clamp(0.0, 1.0);
        let nb = ctx.neural_brightness.clamp(0.28, 2.35);
        let neural_presence = (nb * (0.68 + 0.52 * neural_hi_share)).clamp(0.26, 2.45);
        let neural_warmth = (1.52 - 0.42 * nb).clamp(0.58, 1.42);

        let (base_oq, base_tau, rd_bright) = fant_rd_glottal_params(config.voice, inst_f0, vel, sr);
        let oq_onset = if !ctx.is_legato_in && t < OQ_ONSET_SETTLE_SEC {
            OQ_ONSET_RELAX_DELTA * (1.0 - smoothstep01(t / OQ_ONSET_SETTLE_SEC))
        } else {
            0.0
        };
        let oq_tail = if !ctx.next_is_continuous
            && ctx.dur_sec > 2.0 * OQ_TAIL_RELAX_SEC
            && t > ctx.dur_sec - OQ_TAIL_RELAX_SEC
        {
            OQ_TAIL_RELAX_DELTA
                * smoothstep01((t - (ctx.dur_sec - OQ_TAIL_RELAX_SEC)) / OQ_TAIL_RELAX_SEC)
        } else {
            0.0
        };
        let oq = (base_oq + oq_onset + oq_tail).clamp(MIN_GLOTTAL_OQ, MAX_GLOTTAL_OQ);
        let min_tau = (2.2 * inst_f0) / (sr * (1.0 - oq)).max(1.0);
        let tau = base_tau
            .max(min_tau)
            .clamp(MIN_GLOTTAL_TAU, MAX_GLOTTAL_TAU);
        state.phase += inst_f0 / sr;
        state.phase -= MissingFloatExt::floor(state.phase);
        let (lf, open_gate) = eval_fant_lf_glottal(state.phase, oq, tau);
        let fund = libm::sinf(state.phase * TAU);
        // Sample-rate-invariant +6 dB/oct lip radiation derivative driving upper vocal-tract formants.
        let sr_lip_norm = (sr / 16_000.0).clamp(0.8, 6.0);
        let lip = (lf - state.glottal_prev) * (sr_lip_norm * 1.65 * rd_bright * neural_presence);
        state.glottal_prev = lf;

        let mut choir_side = 0.0_f32;
        let glottal = if is_choir {
            let (mut l_acc, mut r_acc) = (0.0_f32, 0.0_f32);
            for c in 0..CHOIR_VOICES {
                let ratio = crate::fast_math::semitone_ratio(CHOIR_DETUNE_CENTS[c] * 0.01);
                let np = state.choir_phases[c] + (inst_f0 * ratio) / sr;
                state.choir_phases[c] = np - MissingFloatExt::floor(np);
                let (p, _) = eval_fant_lf_glottal(state.choir_phases[c], oq, tau);
                let ang = (CHOIR_PANS[c] + 1.0) * (PI * 0.25);
                l_acc += p * libm::cosf(ang);
                r_acc += p * libm::sinf(ang);
            }
            choir_side = (l_acc - r_acc) * 0.16;
            (l_acc + r_acc) * 0.36
        } else {
            lf * (0.62 + 0.28 * rd_bright) + fund * (0.34 - 0.18 * rd_bright.min(1.0))
        };

        // Glottal-modulated high-frequency aspiration noise (`D4C`-style NSF noise branch).
        let air_alpha = (TAU * 3_400.0 / sr).clamp(0.05, 0.75);
        state.air_lp += air_alpha * (white - state.air_lp);
        let hf_air = white - state.air_lp;
        let aspir = hf_air
            * (breath + 0.04 * (1.0 - vel))
            * open_gate
            * voiced_g
            * neural_presence
            * (0.65 + 0.65 * bark[7]);
        let h_tract_aspir = (0.45 * white + 0.55 * hf_air) * glottal_aspir_on;

        let low_exc = (glottal * voiced_g + aspir * 0.35 + h_tract_aspir * 0.55) * amp;
        let hi_exc = ((glottal + lip) * voiced_g + aspir * 0.65 + h_tract_aspir * 0.95) * amp;

        // Sundberg soprano F1 tracking: jaw opens so F1 stays >= 1.04 * f0 on C5..F5.
        let f1_eff = state.freqs_s[0]
            .max(inst_f0 * 1.04)
            .min(state.freqs_s[1] * 0.86);
        let eff_f = [
            f1_eff,
            state.freqs_s[1],
            state.freqs_s[2],
            state.freqs_s[3],
            state.freqs_s[4],
        ];
        let mut c_sig = low_exc;
        for (casc_stage, (&freq_hz, &bw_hz)) in
            state.casc.iter_mut().zip(eff_f.iter().zip(&post.bws_hz))
        {
            c_sig = casc_stage.process(c_sig, freq_hz, bw_hz, sr);
        }
        let upper_formant_drive = (neural_presence * neural_presence).clamp(0.06, 4.5);
        let mut p_sig = 0.0_f32;
        for k in 0..NUM_TRACT_FORMANTS {
            let src_in = if k == 0 { low_exc } else { hi_exc };
            let rd_scale = if k >= 1 { 0.28 + 1.35 * rd_bright } else { 1.0 };
            let tilt_scale = match k {
                0 => neural_warmth,
                1 => 0.45 + 0.82 * neural_presence,
                2 => 0.28 + 1.55 * upper_formant_drive,
                _ => 0.20 + 2.25 * upper_formant_drive,
            };
            let bw_eff = if k >= 2 {
                post.bws_hz[k] * 1.45
            } else {
                post.bws_hz[k]
            };
            let b_mod = (0.68 + 0.65 * bark[(k + 2).min(NUM_BARK_BANDS - 1)]) * tilt_scale;
            p_sig += state.par[k].process(src_in, eff_f[k], bw_eff, sr)
                * (KLATT_PARALLEL_POLARITY[k] * post.parallel_gains[k] * rd_scale * b_mod);
        }
        let singer_f = SINGERS_FORMANT_HZ * (0.65 + 0.35 * tract_scale);
        let singer_out = state
            .singer_res
            .process(hi_exc, singer_f, SINGERS_FORMANT_BW_HZ, sr)
            * (0.96 * rd_bright * upper_formant_drive);
        let oral_raw = c_sig * (0.24 * neural_warmth) + p_sig * 0.72 + singer_out;
        let oral = if nasal_g > 1.0e-3 {
            state.nasal_zero.process(
                oral_raw * (1.0 - 0.32 * nasal_g),
                NASAL_ZERO_HZ * tract_scale,
                NASAL_ZERO_BW_HZ,
                nasal_g * 0.65,
                sr,
            )
        } else {
            oral_raw
        };
        let nasal = if nasal_g > 1.0e-3 {
            let n0 = state.nasal_lo.process(
                low_exc,
                278.0 * (0.72 + 0.28 * tract_scale),
                NASAL_POLE_BW_HZ,
                sr,
            );
            let n1 = state
                .nasal_hi
                .process(low_exc, NASAL_UPPER_HZ * tract_scale, 210.0, sr);
            (0.84 * n0 + 0.16 * n1) * nasal_g * 0.65
        } else {
            0.0
        };
        let low_reg = ((210.0 - inst_f0).max(0.0) / 120.0).min(1.0);
        let bass_anchor = 1.0 + 1.35 * low_reg;
        let chest_warmth = neural_warmth.max(0.58 + 0.34 * low_reg);
        let chest = (state.chest_res.process(low_exc, inst_f0, 82.0, sr) * 0.34
            + fund * voiced_g * amp * 0.26)
            * chest_warmth
            * bass_anchor;
        let fric_scale = (0.45 + 0.50 * nb).clamp(0.45, 1.35);
        let mono = libm::tanhf(
            (oral + nasal + chest + aspir * amp * 0.28 + fric * amp * fric_scale) * 0.94,
        ) * 0.86;
        let side = if is_choir { choir_side * amp } else { 0.0 };
        left[frame_idx] = soft_limit(left[frame_idx] + mono + side);
        right[frame_idx] = soft_limit(right[frame_idx] + mono - side);
    }
}
