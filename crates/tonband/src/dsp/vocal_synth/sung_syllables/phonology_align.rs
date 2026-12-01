//! Multilingual & English phonological syllable duration estimation (UTF-8 accent folding,
//! CV-mora detection, unstressed suffix modeling) and global dynamic programming (Viterbi)
//! speech-to-syllable boundary alignment.

use alloc::{string::String, vec, vec::Vec};

use super::{compute_open_vowel_envelope, zero_phase_one_pole_lp};

const MIN_SLICE_SAMPLES_PER_SYL: usize = 128;
const MIN_TOTAL_WEIGHT: f32 = 1.0e-4;
const MIN_ENV_PEAK: f32 = 1.0e-5;
const ACTIVE_PAD_SEC: f32 = 0.038;
const DP_HOP_SEC: f32 = 0.004;
const DP_MIN_HOP_SAMPLES: usize = 24;
const DP_MAX_HOP_SAMPLES: usize = 384;
const MIN_SYL_DUR_SEC: f32 = 0.050;
const SIB_HP_CUTOFF_HZ: f32 = 2_800.0;
const ENV_SMOOTH_HZ: f32 = 55.0;

const LOCAL_NORM_RADIUS_SEC: f32 = 0.220;
const MIN_LOCAL_NORM_SAMPLES: usize = 64;
const LOCAL_NORM_STEP_DIV: usize = 8;
const MIN_LOCAL_SCAN_STEP: usize = 8;
const VOWEL_NORM_FLOOR_FRAC: f32 = 0.055;
const TOTAL_NORM_FLOOR_FRAC: f32 = 0.055;
const SIB_NORM_FLOOR_FRAC: f32 = 0.075;
const ACTIVE_DETECTION_THRESH: f32 = 0.22;
const GLOBAL_ACTIVE_FLOOR_FRAC: f32 = 0.055;
const GLOBAL_SIB_FLOOR_FRAC: f32 = 0.14;
const WHISPER_TOTAL_WEIGHT: f32 = 0.58;
const WHISPER_SIB_WEIGHT: f32 = 0.58;

const WEIGHT_FUNCTION_WORD: f32 = 0.56;
const WEIGHT_SHORT_AUX_WORD: f32 = 0.68;
const WEIGHT_REDUCED_SUFFIX: f32 = 0.64;
const WEIGHT_CV_MORA_BASE: f32 = 0.96;
const WEIGHT_DIGIT_SYLLABLE: f32 = 1.05;
const WEIGHT_NON_LATIN_MORA: f32 = 1.00;
const WEIGHT_OPEN_MONOSYLLABLE: f32 = 1.12;
const WEIGHT_DIPHTHONG_NUCLEUS: f32 = 1.24;
const WEIGHT_TENSE_NUCLEUS: f32 = 1.14;
const WEIGHT_RHOTIC_NUCLEUS: f32 = 1.12;
const WEIGHT_CHECKED_LAX_NUCLEUS: f32 = 0.88;
const WEIGHT_CONSONANT_ONLY: f32 = 0.55;
const ONSET_COMPLEX_BONUS: f32 = 0.14;
const ONSET_FRIC_AFFR_BONUS: f32 = 0.10;
const ONSET_SINGLE_BONUS: f32 = 0.04;
const CODA_VOICED_LENGTHENING: f32 = 0.14;
const CODA_SIBILANT_BONUS: f32 = 0.11;
const CODA_CLUSTER_BONUS: f32 = 0.08;
const PHRASE_INITIAL_MULTISYLL_SCALE: f32 = 0.94;
const PHRASE_FINAL_LENGTHENING: f32 = 1.38;
const CV_PHRASE_FINAL_LENGTHENING: f32 = 1.16;
const MIN_SYL_WEIGHT: f32 = 0.42;
const MAX_SYL_WEIGHT: f32 = 2.10;
const CV_OPEN_SYLLABLE_RATIO_THRESH: f32 = 0.62;

const COST_VALLEY_VOWEL: f32 = 2.85;
const COST_VALLEY_TOTAL: f32 = 0.45;
const COST_FRICATIVE_MID_CUT: f32 = 0.85;
const BONUS_PRE_FRICATIVE_EDGE: f32 = 0.56;
const BONUS_PRE_VOWEL_RISE: f32 = 0.42;
const COST_DURATION_LOG_SQ: f32 = 1.35;
const COST_POS_PRIOR_SQ: f32 = 0.55;
const POS_PRIOR_SPAN_FRAC: f32 = 0.35;
const MIN_POS_PRIOR_FRAMES: f32 = 4.0;
const COST_MISSING_NUCLEUS: f32 = 2.65;
const COST_DEVOICED_MORA_NUCLEUS: f32 = 0.75;
const NUCLEUS_SATURATION_FRAC: f32 = 0.24;
const MAX_DUR_RATIO: f32 = 2.45;
const MIN_DUR_RATIO: f32 = 0.34;
const UNREACHABLE_COST: f32 = 1.0e12;
const VOWEL_RISE_LOOKAHEAD_FRAMES: usize = 4;
const FRIC_LOOKAHEAD_FRAMES: usize = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OnsetManner {
    Vowel,
    VoicelessObstruent,
    SonorantOrVoiced,
}

#[inline]
#[must_use]
const fn is_vowel_byte(b: u8) -> bool {
    matches!(b, b'a' | b'e' | b'i' | b'o' | b'u' | b'y')
}

/// Folds Unicode accented Latin letters (`á -> a`, `ü -> u`, `ñ -> n`, `ß -> ss`) into ASCII
/// phonological equivalents while tracking digits and non-Latin scripts (`CJK`/kana).
#[must_use]
fn normalize_syllable_orthography(syl: &str) -> (String, bool, bool, bool) {
    let mut folded = String::with_capacity(syl.len());
    let mut has_accent = false;
    let mut has_digit = false;
    let mut has_non_latin = false;

    for ch in syl.chars() {
        if ch.is_ascii_alphabetic() {
            folded.push(ch.to_ascii_lowercase());
        } else if ch.is_ascii_digit() {
            has_digit = true;
        } else if ch.is_alphabetic() {
            match ch {
                'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'À' | 'Á' | 'Â' | 'Ã'
                | 'Ä' | 'Å' | 'Ā' => {
                    folded.push('a');
                    has_accent = true;
                }
                'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'È' | 'É' | 'Ê' | 'Ë'
                | 'Ē' => {
                    folded.push('e');
                    has_accent = true;
                }
                'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ĭ' | 'į' | 'Ì' | 'Í' | 'Î' | 'Ï' | 'Ī' =>
                {
                    folded.push('i');
                    has_accent = true;
                }
                'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö'
                | 'Ø' | 'Ō' => {
                    folded.push('o');
                    has_accent = true;
                }
                'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'Ù' | 'Ú' | 'Û' | 'Ü' | 'Ū' =>
                {
                    folded.push('u');
                    has_accent = true;
                }
                'ý' | 'ÿ' | 'Ý' | 'Ÿ' => {
                    folded.push('y');
                    has_accent = true;
                }
                'ñ' | 'ń' | 'ň' | 'Ñ' | 'Ń' => {
                    folded.push('n');
                    has_accent = true;
                }
                'ç' | 'ć' | 'č' | 'Ç' | 'Ć' | 'Č' => {
                    folded.push('c');
                    has_accent = true;
                }
                'ß' => {
                    folded.push_str("ss");
                    has_accent = true;
                }
                'ś' | 'š' | 'ş' | 'Ś' | 'Š' => {
                    folded.push('s');
                    has_accent = true;
                }
                'ź' | 'ż' | 'ž' | 'Ź' | 'Ż' | 'Ž' => {
                    folded.push('z');
                    has_accent = true;
                }
                'ł' | 'Ł' => {
                    folded.push('l');
                    has_accent = true;
                }
                _ => {
                    has_non_latin = true;
                }
            }
        }
    }
    (folded, has_accent, has_digit, has_non_latin)
}

#[must_use]
fn classify_syllable_onset(folded: &str, has_non_latin: bool) -> OnsetManner {
    if has_non_latin && folded.is_empty() {
        return OnsetManner::SonorantOrVoiced;
    }
    if matches!(
        folded,
        "the"
            | "this"
            | "that"
            | "these"
            | "those"
            | "there"
            | "their"
            | "them"
            | "they"
            | "than"
            | "though"
    ) || folded.starts_with("kn")
        || folded.starts_with("wr")
    {
        return OnsetManner::SonorantOrVoiced;
    }
    if matches!(folded, "hour" | "hours" | "honest" | "hola") {
        return OnsetManner::Vowel;
    }
    let bytes = folded.as_bytes();
    let Some(&first) = bytes.first() else {
        return OnsetManner::SonorantOrVoiced;
    };
    if matches!(first, b'a' | b'e' | b'i' | b'o' | b'u') {
        return OnsetManner::Vowel;
    }
    if matches!(first, b's' | b'f' | b'h' | b'c' | b'p' | b't' | b'k' | b'q') {
        return OnsetManner::VoicelessObstruent;
    }
    OnsetManner::SonorantOrVoiced
}

#[must_use]
fn is_cv_mora_line(syllables: &[&str]) -> bool {
    if syllables.len() < 3 {
        return false;
    }
    let mut open_or_nasal = 0_usize;
    let mut has_non_english_cue = false;
    for &raw in syllables {
        let (folded, has_accent, _, has_non_latin) = normalize_syllable_orthography(raw);
        if has_accent || has_non_latin {
            has_non_english_cue = true;
        }
        let b = folded.as_bytes();
        if has_non_latin
            || b.last().is_some_and(|&c| {
                matches!(c, b'a' | b'e' | b'i' | b'o' | b'u' | b'n') && b.len() <= 3
            })
        {
            open_or_nasal += 1;
        }
    }
    let ratio = (open_or_nasal as f32) / (syllables.len() as f32);
    has_non_english_cue || ratio >= CV_OPEN_SYLLABLE_RATIO_THRESH
}

#[must_use]
fn is_potentially_devoiced_mora(folded: &str) -> bool {
    matches!(
        folded,
        "ki" | "shi" | "chi" | "tsu" | "ku" | "su" | "fu" | "pi" | "pu" | "hi"
    )
}

/// Estimates natural spoken syllable duration weight from orthography and phrase position.
#[must_use]
pub(super) fn syllable_spoken_duration_weight(syl: &str, idx: usize, count: usize) -> f32 {
    syllable_spoken_duration_weight_with_mode(syl, idx, count, false)
}

#[must_use]
fn syllable_spoken_duration_weight_with_mode(
    syl: &str,
    idx: usize,
    count: usize,
    cv_mora_mode: bool,
) -> f32 {
    let (clean, has_accent, has_digit, has_non_latin) = normalize_syllable_orthography(syl);
    let bytes = clean.as_bytes();
    if bytes.is_empty() {
        if has_digit {
            return WEIGHT_DIGIT_SYLLABLE;
        }
        if has_non_latin {
            return WEIGHT_NON_LATIN_MORA;
        }
        return WEIGHT_CHECKED_LAX_NUCLEUS;
    }

    let is_final = idx + 1 == count && count > 1;
    if cv_mora_mode && !has_digit {
        let base = if bytes.iter().any(|&b| is_vowel_byte(b)) {
            let long_v = ["aa", "ii", "uu", "ee", "oo", "ou"]
                .iter()
                .any(|p| clean.contains(p));
            if long_v || has_accent {
                WEIGHT_TENSE_NUCLEUS
            } else {
                WEIGHT_CV_MORA_BASE
            }
        } else {
            WEIGHT_CONSONANT_ONLY
        };
        let pos = if is_final {
            base * CV_PHRASE_FINAL_LENGTHENING
        } else {
            base
        };
        return pos.clamp(MIN_SYL_WEIGHT, MAX_SYL_WEIGHT);
    }

    let base = if !has_accent
        && !is_final
        && matches!(
            clean.as_str(),
            "a" | "an" | "the" | "to" | "in" | "of" | "at" | "on" | "or" | "as" | "by"
        ) {
        WEIGHT_FUNCTION_WORD
    } else if !has_accent
        && !is_final
        && matches!(
            clean.as_str(),
            "for"
                | "and"
                | "but"
                | "are"
                | "our"
                | "your"
                | "their"
                | "my"
                | "we"
                | "you"
                | "be"
                | "so"
                | "no"
                | "do"
                | "it"
                | "is"
                | "if"
                | "up"
                | "us"
        )
    {
        WEIGHT_SHORT_AUX_WORD
    } else if !has_accent
        && idx > 0
        && (matches!(
            clean.as_str(),
            "ing"
                | "ed"
                | "er"
                | "ers"
                | "en"
                | "el"
                | "le"
                | "al"
                | "ly"
                | "ry"
                | "ery"
                | "ty"
                | "ny"
                | "sy"
                | "cy"
                | "gy"
                | "dy"
                | "by"
                | "et"
                | "it"
                | "ow"
                | "ows"
                | "es"
                | "est"
                | "ness"
                | "ment"
                | "ful"
                | "less"
                | "tion"
                | "sion"
                | "ous"
        ) || (bytes.len() <= 4
            && !is_vowel_byte(bytes[0])
            && (clean.ends_with("er") || clean.ends_with("en") || clean.ends_with("le"))))
    {
        WEIGHT_REDUCED_SUFFIX
    } else {
        estimate_lexical_syllable_weight(&clean, bytes, has_accent)
    };

    let positioned = if is_final {
        base * PHRASE_FINAL_LENGTHENING
    } else if idx == 0 && count > 2 {
        base * PHRASE_INITIAL_MULTISYLL_SCALE
    } else {
        base
    };
    positioned.clamp(MIN_SYL_WEIGHT, MAX_SYL_WEIGHT)
}

#[must_use]
fn estimate_lexical_syllable_weight(s: &str, bytes: &[u8], has_accent: bool) -> f32 {
    let first_v = bytes.iter().position(|&b| is_vowel_byte(b));
    let Some(v_start) = first_v else {
        return WEIGHT_CONSONANT_ONLY;
    };
    let onset = &s[..v_start];
    let rime = &s[v_start..];

    let onset_bonus = if onset.len() >= 2
        && !matches!(onset, "th" | "sh" | "ch" | "ph" | "wh" | "gh" | "kn" | "wr")
    {
        ONSET_COMPLEX_BONUS
    } else if matches!(onset, "ch" | "sh" | "th" | "ph" | "wh" | "s" | "f" | "j") {
        ONSET_FRIC_AFFR_BONUS
    } else if !onset.is_empty() {
        ONSET_SINGLE_BONUS
    } else {
        0.0
    };

    let lax_silent_e_exception = matches!(
        s,
        "love" | "come" | "some" | "done" | "none" | "gone" | "give" | "live" | "have" | "move"
    );
    let has_silent_e = !has_accent
        && !lax_silent_e_exception
        && bytes.len() >= 4
        && bytes[bytes.len() - 1] == b'e'
        && !is_vowel_byte(bytes[bytes.len() - 2])
        && is_vowel_byte(bytes[bytes.len() - 3]);
    let has_diphthong = [
        "igh", "ire", "our", "ear", "air", "are", "ai", "ay", "ei", "ey", "oi", "oy", "ou", "ow",
        "au", "aw", "oa", "oe",
    ]
    .iter()
    .any(|pat| rime.contains(pat))
        || has_silent_e
        || rime.ends_with("ind")
        || rime.ends_with("ild")
        || rime.ends_with("old")
        || rime.ends_with("olt")
        || rime.ends_with("oll")
        || rime.ends_with("all")
        || rime.ends_with("alk")
        || matches!(
            s,
            "i" | "im" | "ive" | "id" | "ill" | "dont" | "wont" | "cant"
        )
        || (bytes.len() <= 3 && bytes.ends_with(b"y"));
    let has_tense_digraph = ["ee", "ea", "oo", "ie", "ue", "ew", "ui"]
        .iter()
        .any(|pat| rime.contains(pat));
    let has_rhotic = ["ar", "or", "ur", "ir", "er"]
        .iter()
        .any(|pat| rime.contains(pat));
    let is_open_vowel = bytes.last().is_some_and(|&b| is_vowel_byte(b));

    let nucleus = if has_diphthong {
        WEIGHT_DIPHTHONG_NUCLEUS
    } else if has_tense_digraph || (has_accent && is_open_vowel) {
        WEIGHT_TENSE_NUCLEUS
    } else if has_rhotic {
        WEIGHT_RHOTIC_NUCLEUS
    } else if is_open_vowel {
        WEIGHT_OPEN_MONOSYLLABLE
    } else {
        WEIGHT_CHECKED_LAX_NUCLEUS
    };

    let effective_end = if has_silent_e {
        bytes.len() - 1
    } else {
        bytes.len()
    };
    let coda_start = bytes[..effective_end]
        .iter()
        .rposition(|&b| is_vowel_byte(b))
        .map_or(effective_end, |p| p + 1);
    let coda = &bytes[coda_start..effective_end];
    let coda_bonus = if coda.is_empty() {
        0.0
    } else {
        let last_c = coda[coda.len() - 1];
        let sibilant = if matches!(last_c, b's' | b'z' | b'x')
            || coda.ends_with(b"sh")
            || coda.ends_with(b"ch")
            || s.ends_with("ce")
            || s.ends_with("se")
            || s.ends_with("ge")
        {
            CODA_SIBILANT_BONUS
        } else {
            0.0
        };
        let voiced = if matches!(
            last_c,
            b'm' | b'n' | b'l' | b'r' | b'v' | b'z' | b'd' | b'g' | b'b'
        ) {
            CODA_VOICED_LENGTHENING
        } else {
            0.0
        };
        let cluster = if coda.len() >= 2
            && !matches!(
                coda,
                b"ng" | b"ck" | b"sh" | b"ch" | b"th" | b"ll" | b"ss" | b"ff"
            ) {
            CODA_CLUSTER_BONUS
        } else {
            0.0
        };
        sibilant + voiced + cluster
    };

    nucleus + onset_bonus + coda_bonus
}

struct FrameFeatures {
    vowel: Vec<f32>,
    total: Vec<f32>,
    sibilant: Vec<f32>,
    hop: usize,
}

#[must_use]
fn extract_alignment_frames(mono: &[f32], sr: f32) -> (FrameFeatures, usize, usize) {
    let n = mono.len();
    let (venv, _) = compute_open_vowel_envelope(mono, sr);
    let lp_sib = zero_phase_one_pole_lp(mono, SIB_HP_CUTOFF_HZ, sr);
    let tot_abs: Vec<f32> = mono.iter().map(|&x| x.abs()).collect();
    let sib_abs: Vec<f32> = mono
        .iter()
        .zip(&lp_sib)
        .map(|(&s, &l)| (s - l).abs())
        .collect();
    let tot_env = zero_phase_one_pole_lp(&tot_abs, ENV_SMOOTH_HZ, sr);
    let sib_env = zero_phase_one_pole_lp(&sib_abs, ENV_SMOOTH_HZ, sr);

    let v_max = venv.iter().fold(MIN_ENV_PEAK, |m, &x| m.max(x));
    let t_max = tot_env.iter().fold(MIN_ENV_PEAK, |m, &x| m.max(x));
    let s_max = sib_env.iter().fold(MIN_ENV_PEAK, |m, &x| m.max(x));

    let local_rad = (libm::roundf(LOCAL_NORM_RADIUS_SEC * sr) as usize).max(MIN_LOCAL_NORM_SAMPLES);
    let local_step = (local_rad / LOCAL_NORM_STEP_DIV).max(MIN_LOCAL_SCAN_STEP);
    let v_floor = VOWEL_NORM_FLOOR_FRAC * v_max;
    let t_floor = TOTAL_NORM_FLOOR_FRAC * t_max;
    let s_floor = SIB_NORM_FLOOR_FRAC * s_max;

    let hop = (libm::roundf(DP_HOP_SEC * sr) as usize)
        .clamp(DP_MIN_HOP_SAMPLES, DP_MAX_HOP_SAMPLES)
        .max(1);
    let n_frames = n.div_ceil(hop).max(2);
    let mut vowel = Vec::with_capacity(n_frames);
    let mut total = Vec::with_capacity(n_frames);
    let mut sibilant = Vec::with_capacity(n_frames);
    let mut global_active = Vec::with_capacity(n_frames);
    for fi in 0..n_frames {
        let s0 = (fi * hop).min(n - 1);
        let s1 = ((fi + 1) * hop).min(n).max(s0 + 1);
        let inv = 1.0 / ((s1 - s0) as f32);
        let w_lo = s0.saturating_sub(local_rad);
        let w_hi = (s1 + local_rad).min(n);
        let mut loc_v = v_floor;
        let mut loc_t = t_floor;
        let mut loc_s = s_floor;
        let mut scan = w_lo;
        while scan < w_hi {
            loc_v = loc_v.max(venv[scan]);
            loc_t = loc_t.max(tot_env[scan]);
            loc_s = loc_s.max(sib_env[scan]);
            scan += local_step;
        }
        let raw_v = venv[s0..s1].iter().sum::<f32>() * inv;
        let raw_t = tot_env[s0..s1].iter().sum::<f32>() * inv;
        let raw_s = sib_env[s0..s1].iter().sum::<f32>() * inv;
        vowel.push((raw_v / loc_v).clamp(0.0, 1.0));
        total.push((raw_t / loc_t).clamp(0.0, 1.0));
        sibilant.push((raw_s / loc_s).clamp(0.0, 1.0));
        global_active.push(
            raw_v >= GLOBAL_ACTIVE_FLOOR_FRAC * v_max
                || raw_t >= GLOBAL_ACTIVE_FLOOR_FRAC * t_max
                || raw_s >= GLOBAL_SIB_FLOOR_FRAC * s_max,
        );
    }

    let is_active = |fi: usize| {
        global_active[fi]
            && vowel[fi]
                .max(WHISPER_TOTAL_WEIGHT * total[fi])
                .max(WHISPER_SIB_WEIGHT * sibilant[fi])
                >= ACTIVE_DETECTION_THRESH
    };
    let first_act = (0..n_frames)
        .find(|&fi| is_active(fi))
        .map_or(0, |fi| fi * hop);
    let last_act = (0..n_frames)
        .rev()
        .find(|&fi| is_active(fi))
        .map_or_else(|| n.saturating_sub(1), |fi| ((fi + 1) * hop).min(n));
    let pad = (libm::roundf(ACTIVE_PAD_SEC * sr) as usize).max(1);
    let active_lo = first_act.saturating_sub(pad);
    let active_hi = (last_act + pad).min(n);
    (
        FrameFeatures {
            vowel,
            total,
            sibilant,
            hop,
        },
        active_lo,
        active_hi,
    )
}

#[must_use]
fn compute_boundary_cost(feat: &FrameFeatures, f_idx: usize, next_onset: OnsetManner) -> f32 {
    let last = feat.vowel.len() - 1;
    let idx = f_idx.min(last);
    let v = feat.vowel[idx];
    let t = feat.total[idx];
    let s = feat.sibilant[idx];
    let mut cost = COST_VALLEY_VOWEL * v + COST_VALLEY_TOTAL * t;

    match next_onset {
        OnsetManner::VoicelessObstruent => {
            let fut = (idx + FRIC_LOOKAHEAD_FRAMES).min(last);
            let sib_rise = (feat.sibilant[fut] - s).max(0.0);
            let prev = idx.saturating_sub(2);
            let mid_fric = s.min(feat.sibilant[prev]);
            cost += COST_FRICATIVE_MID_CUT * mid_fric - BONUS_PRE_FRICATIVE_EDGE * sib_rise;
        }
        OnsetManner::Vowel => {
            let fut = (idx + VOWEL_RISE_LOOKAHEAD_FRAMES).min(last);
            let v_rise = (feat.vowel[fut] - v).max(0.0);
            cost -= BONUS_PRE_VOWEL_RISE * v_rise;
        }
        OnsetManner::SonorantOrVoiced => {}
    }
    cost
}

/// Segments mono speech `mono` into `syllables.len()` `(start_sample, end_sample)` intervals via
/// global dynamic programming over oral open-vowel valleys, consonant onset cues, and phonological
/// syllable duration priors.
#[must_use]
pub(super) fn align_speech_to_syllables(
    mono: &[f32],
    sr: f32,
    syllables: &[&str],
) -> Vec<(usize, usize)> {
    let count = syllables.len().max(1);
    let n = mono.len();
    if n == 0 {
        return vec![(0, 0); count];
    }
    if n < count * MIN_SLICE_SAMPLES_PER_SYL {
        return (0..count)
            .map(|i| ((i * n) / count, ((i + 1) * n) / count))
            .collect();
    }

    let (feat, active_lo, active_hi) = extract_alignment_frames(mono, sr);
    if count == 1 {
        let hi = active_hi.max(active_lo.saturating_add(1)).min(n);
        return vec![(active_lo.min(hi.saturating_sub(1)), hi)];
    }

    let cv_mode = is_cv_mora_line(syllables);
    let weights: Vec<f32> = super::japanese_mora::try_japanese_mora_weights(syllables)
        .unwrap_or_else(|| {
            syllables
                .iter()
                .enumerate()
                .map(|(i, &s)| syllable_spoken_duration_weight_with_mode(s, i, count, cv_mode))
                .collect()
        });
    let total_w = weights.iter().sum::<f32>().max(MIN_TOTAL_WEIGHT);

    let mut onsets = Vec::with_capacity(count);
    let mut devoiced_mora = Vec::with_capacity(count);
    for &s in syllables {
        let (folded, _, _, has_non_latin) = normalize_syllable_orthography(s);
        onsets.push(classify_syllable_onset(&folded, has_non_latin));
        devoiced_mora.push(cv_mode && is_potentially_devoiced_mora(&folded));
    }

    let m = feat.vowel.len();
    let active_f0 = (active_lo / feat.hop).min(m.saturating_sub(count));
    let active_f1 = (active_hi.div_ceil(feat.hop)).clamp(active_f0 + count, m);
    let active_frames = active_f1 - active_f0;
    let active_span_f = active_frames as f32;

    let exp_dur: Vec<f32> = weights
        .iter()
        .map(|&w| ((w / total_w) * active_span_f).max(2.0))
        .collect();
    let mut nom_frame = Vec::with_capacity(count + 1);
    nom_frame.push(active_f0 as f32);
    let mut cum = 0.0_f32;
    for (k, &w) in weights.iter().enumerate() {
        cum += w;
        if k + 1 == count {
            nom_frame.push(active_f1 as f32);
        } else {
            nom_frame.push((active_f0 as f32) + (cum / total_w) * active_span_f);
        }
    }

    let min_frames = (libm::roundf(MIN_SYL_DUR_SEC * sr / (feat.hop as f32)) as usize)
        .clamp(1, (active_frames / (count * 2).max(1)).max(1));
    let stride = m + 1;
    let mut dp = vec![UNREACHABLE_COST; (count + 1) * stride];
    let mut back = vec![active_f0; (count + 1) * stride];
    dp[active_f0] = 0.0;

    for k in 0..count {
        let is_last = k + 1 == count;
        let rem = count - 1 - k;
        let j_min = if is_last {
            active_f1
        } else {
            active_f0 + (k + 1) * min_frames
        };
        let j_max = if is_last {
            active_f1
        } else {
            active_f1.saturating_sub(rem * min_frames)
        };
        if j_min > j_max {
            continue;
        }
        let expected = exp_dur[k];
        let min_step =
            ((libm::floorf(MIN_DUR_RATIO * expected) as usize).max(min_frames)).min(active_frames);
        let max_step = (libm::ceilf(MAX_DUR_RATIO * expected) as usize + 4).max(min_step);
        let pos_norm = (POS_PRIOR_SPAN_FRAC * active_span_f).max(MIN_POS_PRIOR_FRAMES);
        let nuc_weight = if devoiced_mora[k] {
            COST_DEVOICED_MORA_NUCLEUS
        } else {
            COST_MISSING_NUCLEUS
        };

        let i_lo = if k == 0 {
            active_f0
        } else {
            active_f0 + k * min_frames
        };
        let i_hi = if k == 0 {
            active_f0
        } else {
            active_f1.saturating_sub((rem + 1) * min_frames)
        };
        for i in i_lo..=i_hi {
            let prev_cost = dp[k * stride + i];
            if prev_cost >= UNREACHABLE_COST * 0.5 {
                continue;
            }
            let lo = (i + min_step).max(j_min);
            let hi = (i + max_step).min(j_max);
            if lo > hi {
                continue;
            }
            // Syllable `k` covers frames `[i, j)`: scan `i..(lo - 1)` up front, then fold `j - 1`
            // on each step so frame `j` (belonging to syllable `k + 1`) never leaks nucleus credit!
            let mut seg_max_v = 0.0_f32;
            for &v in &feat.vowel[i..lo.saturating_sub(1).max(i)] {
                seg_max_v = seg_max_v.max(v);
            }
            for j in lo..=hi {
                let last_in_seg = j.saturating_sub(1).min(feat.vowel.len() - 1);
                let frame_act = if devoiced_mora[k] {
                    feat.vowel[last_in_seg].max(0.65 * feat.sibilant[last_in_seg])
                } else {
                    feat.vowel[last_in_seg]
                };
                seg_max_v = seg_max_v.max(frame_act);

                let eff_dur = (j - i).max(min_frames) as f32;
                let log_ratio = libm::logf(eff_dur / expected);
                let dur_cost = COST_DURATION_LOG_SQ * log_ratio * log_ratio;
                let nuc_deficit = 1.0 - (seg_max_v / NUCLEUS_SATURATION_FRAC).clamp(0.0, 1.0);
                let nuc_cost = nuc_weight * nuc_deficit * nuc_deficit;
                let bound_cost = if is_last {
                    0.0
                } else {
                    let pos_err = ((j as f32) - nom_frame[k + 1]) / pos_norm;
                    compute_boundary_cost(&feat, j, onsets[k + 1])
                        + COST_POS_PRIOR_SQ * pos_err * pos_err
                };
                let cand = prev_cost + dur_cost + nuc_cost + bound_cost;
                let next_cell = (k + 1) * stride + j;
                if cand < dp[next_cell] {
                    dp[next_cell] = cand;
                    back[next_cell] = i;
                }
            }
        }
    }

    if dp[count * stride + active_f1] >= UNREACHABLE_COST * 0.5 {
        return (0..count)
            .map(|k| {
                let s0 = if k == 0 {
                    active_lo
                } else {
                    (libm::roundf(nom_frame[k]) as usize * feat.hop).clamp(active_lo, active_hi)
                };
                let s1 = if k + 1 == count {
                    active_hi.max(s0)
                } else {
                    (libm::roundf(nom_frame[k + 1]) as usize * feat.hop).clamp(s0, active_hi)
                };
                (s0, s1)
            })
            .collect();
    }

    let mut frame_bounds = vec![active_f0; count + 1];
    frame_bounds[count] = active_f1;
    for k in (1..=count).rev() {
        frame_bounds[k - 1] = back[k * stride + frame_bounds[k]];
    }
    (0..count)
        .map(|k| {
            let s0 = if k == 0 {
                active_lo
            } else {
                (frame_bounds[k] * feat.hop).clamp(active_lo, active_hi)
            };
            let s1 = if k + 1 == count {
                active_hi.max(s0)
            } else {
                (frame_bounds[k + 1] * feat.hop).clamp(s0, active_hi)
            };
            (s0, s1)
        })
        .collect()
}
