//! Phonetic vowel/consonant formant profiles, Nyquist-guarded Klatt cascade/parallel resonators,
//! zero-mean $C^1$-continuous Fant-LF glottal flow, and standalone Klatt phrase synthesis.

use alloc::{string::String, vec, vec::Vec};

use super::{
    ConsonantProfile, MAX_SYLLABLE_DURATION_SECS, MIN_SYLLABLE_DURATION_SECS, SynthesizedVocal,
    VocalSynthConfig, VoicePreset, VowelFormants, sung_syllables,
};
use crate::fast_math::ext::MissingFloatExt;

const KLATT_CHOIR_SINGERS_LO_HZ: f32 = 3_020.0;
const KLATT_CHOIR_SINGERS_HI_HZ: f32 = 3_520.0;
const KLATT_CHOIR_SINGERS_BW_HZ: f32 = 230.0;
const KLATT_CHOIR_TILT_HZ: f32 = 4_000.0;
const KLATT_SOLO_TILT_HZ: f32 = 2_850.0;
const KLATT_CHOIR_DIFF_NORM_HZ: f32 = 520.0;
const KLATT_CHOIR_DIFF_CLAMP: f32 = 2.8;
const KLATT_CHOIR_SF_GAIN: f32 = 0.24;
const KLATT_CHOIR_AIR_HP_HZ: f32 = 5_000.0;
const KLATT_CHOIR_AIR_LP_HZ: f32 = 13_800.0;
const KLATT_CHOIR_AIR_NYQ_FRAC: f32 = 0.44;
const KLATT_CHOIR_REF_BREATH: f32 = 0.045;
const KLATT_CHOIR_AIR_BASE: f32 = 0.095;
const KLATT_CHOIR_AIR_SLOPE: f32 = 0.65;
const KLATT_REF_NOISE_SR_HZ: f32 = 44_100.0;
const MIN_KLATT_SAMPLE_RATE_HZ: f32 = 8_000.0;
const MAX_KLATT_SAMPLE_RATE_HZ: f32 = 192_000.0;
const MIN_KLATT_SYLLABLE_FRAMES: usize = 256;
const MAX_KLATT_TOTAL_FRAMES: usize = 192_000 * 60;
const MAX_FORMANT_SHIFT_SEMITONES: f32 = 24.0;
const MIN_TRACT_SCALE: f32 = 0.45;
const MAX_TRACT_SCALE: f32 = 2.25;
const MIN_BASE_F0_HZ: f32 = 30.0;
const MAX_BASE_F0_HZ: f32 = 2_200.0;
const FALLBACK_C4_F0_HZ: f32 = 261.625_55;
const NYQUIST_F0_FRAC: f32 = 0.42;

#[derive(Default)]
struct KlattChoirPresenceState {
    prev_glottal: f32,
    sf_lo: FormantResonator,
    sf_hi: FormantResonator,
    air_hp1: f32,
    air_hp2: f32,
    air_lp1: f32,
    air_lp2: f32,
}

impl KlattChoirPresenceState {
    #[inline]
    #[must_use]
    fn step(
        &mut self,
        (glottal_lp, white, pulse_mod): (f32, f32, f32),
        (tract_scale, breathiness, voiced_gain, syl_env, sr): (f32, f32, f32, f32, f32),
    ) -> f32 {
        let diff_scale = sr / (core::f32::consts::TAU * KLATT_CHOIR_DIFF_NORM_HZ);
        let g_diff = ((glottal_lp - self.prev_glottal) * diff_scale)
            .clamp(-KLATT_CHOIR_DIFF_CLAMP, KLATT_CHOIR_DIFF_CLAMP);
        self.prev_glottal = glottal_lp;
        let sf_exc = g_diff * voiced_gain * syl_env;
        let sf_scale = 0.65 + 0.35 * tract_scale;
        let ring_lo = self.sf_lo.process(
            sf_exc,
            KLATT_CHOIR_SINGERS_LO_HZ * sf_scale,
            KLATT_CHOIR_SINGERS_BW_HZ,
            sr,
        );
        let ring_hi = self.sf_hi.process(
            sf_exc,
            KLATT_CHOIR_SINGERS_HI_HZ * sf_scale,
            KLATT_CHOIR_SINGERS_BW_HZ,
            sr,
        );
        let hp_a = (1.0 - libm::expf(-core::f32::consts::TAU * KLATT_CHOIR_AIR_HP_HZ / sr))
            .clamp(0.01, 0.85);
        let lp_hz = KLATT_CHOIR_AIR_LP_HZ.min(sr * KLATT_CHOIR_AIR_NYQ_FRAC);
        let lp_a = (1.0 - libm::expf(-core::f32::consts::TAU * lp_hz / sr)).clamp(0.01, 0.90);
        self.air_hp1 += hp_a * (white - self.air_hp1);
        let hp1 = white - self.air_hp1;
        self.air_hp2 += hp_a * (hp1 - self.air_hp2);
        let hp2 = hp1 - self.air_hp2;
        self.air_lp1 += lp_a * (hp2 - self.air_lp1);
        self.air_lp2 += lp_a * (self.air_lp1 - self.air_lp2);
        let psd_scale = libm::sqrtf((sr / KLATT_REF_NOISE_SR_HZ).clamp(0.5, 2.5));
        let air_gain = psd_scale
            * (KLATT_CHOIR_AIR_BASE * (breathiness / KLATT_CHOIR_REF_BREATH).clamp(0.0, 1.0)
                + breathiness * KLATT_CHOIR_AIR_SLOPE);
        let air = self.air_lp2 * air_gain * (0.30 + 0.70 * pulse_mod) * voiced_gain * syl_env;
        (0.55 * ring_lo + 0.45 * ring_hi) * KLATT_CHOIR_SF_GAIN + air
    }
}

const fn klatt_vf(f1: f32, f2: f32, f3: f32, nasal: f32) -> VowelFormants {
    VowelFormants { f1, f2, f3, nasal }
}

/// Disambiguates irregular English vowel spellings (`ow`, `ou`, short `oo`, short `ea`, 4-way
/// `ear`, silent letters, and `-tion/-sion/-ture/-sure/-ous`) for standalone Klatt synthesis.
#[must_use]
fn lookup_klatt_irregular_vowel(
    lower: &str,
    nasal: f32,
) -> Option<(VowelFormants, Option<VowelFormants>)> {
    let dip_oh = (
        klatt_vf(450.0, 850.0, 2380.0, nasal),
        Some(klatt_vf(340.0, 880.0, 2280.0, nasal)),
    );
    let dip_ey = (
        klatt_vf(530.0, 1840.0, 2480.0, nasal),
        Some(klatt_vf(390.0, 1990.0, 2550.0, nasal)),
    );
    let res =
        match lower {
            "key" | "keys" | "people" | "field" | "shield" | "yield" | "piece" | "peace"
            | "league" => (klatt_vf(270.0, 2290.0, 3010.0, nasal), None),
            "height" | "heights" | "eye" | "eyes" | "buy" | "guy" | "guide" | "guile" | "sign"
            | "align" | "design" | "climb" | "child" | "wild" | "mild" | "find" | "mind"
            | "kind" | "blind" | "aisle" | "isle" | "island" | "choir" => (
                klatt_vf(730.0, 1090.0, 2440.0, nasal),
                Some(klatt_vf(390.0, 1990.0, 2550.0, nasal)),
            ),
            "great" | "break" | "breaks" | "steak" | "weigh" | "weight" | "eight" | "reign"
            | "vein" | "vague" | "plague" | "hasten" | "chasten" => dip_ey,
            "low" | "glow" | "slow" | "flow" | "know" | "known" | "show" | "shown" | "snow"
            | "grow" | "grown" | "blow" | "blown" | "throw" | "thrown" | "crow" | "row" | "tow"
            | "own" | "bowl" | "soul" | "though" | "although" | "dough" | "shoulder"
            | "boulder" | "whole" | "wholly" | "rogue" | "folk" | "yolk" | "comb" | "hold"
            | "gold" | "cold" | "old" | "bold" | "told" | "fold" | "sold" | "home" | "ghost"
            | "most" | "post" | "host" | "both" => dip_oh,
            "good" | "look" | "book" | "took" | "shook" | "cook" | "hook" | "brook" | "foot"
            | "wood" | "stood" | "hood" | "wool" | "soot" | "could" | "would" | "should"
            | "put" | "full" | "pull" | "push" | "bush" | "wolf" => {
                (klatt_vf(420.0, 1010.0, 2280.0, nasal), None)
            }
            "you" | "youth" | "through" | "to" | "do" | "two" | "who" | "whose" | "whom"
            | "move" | "prove" | "lose" | "tomb" | "womb" | "group" | "soup" | "wound" | "true"
            | "blue" => (klatt_vf(300.0, 870.0, 2240.0, nasal), None),
            "head" | "dead" | "bread" | "breath" | "death" | "spread" | "thread" | "tread"
            | "dread" | "sweat" | "threat" | "deaf" | "meant" | "dealt" | "wealth" | "health"
            | "realm" | "breast" | "heavy" | "heaven" | "feather" | "weather" | "leather"
            | "measure" | "pleasure" | "treasure" | "said" | "says" | "any" | "many" | "friend"
            | "guess" | "guest" | "debt" | "wrestle" | "nestle" => {
                (klatt_vf(530.0, 1840.0, 2480.0, nasal), None)
            }
            "touch" | "young" | "rough" | "tough" | "enough" | "love" | "come" | "some" | "one"
            | "once" | "done" | "none" | "blood" | "flood" | "country" | "couple" | "double"
            | "trouble" | "tongue" | "numb" | "thumb" | "dumb" | "crumb" | "hustle" | "rustle"
            | "bustle" | "what" | "of" => (klatt_vf(600.0, 1210.0, 2420.0, nasal), None),
            "thought" | "bought" | "brought" | "fought" | "sought" | "caught" | "taught"
            | "walk" | "talk" | "chalk" | "stalk" | "all" | "call" | "fall" | "wall" | "tall"
            | "hall" | "four" | "pour" | "your" | "court" | "course" | "mourn" | "source"
            | "door" | "floor" | "cough" | "broad" | "warm" | "warn" | "war" | "soften"
            | "often" | "wrong" | "gone" => (klatt_vf(520.0, 880.0, 2380.0, nasal), None),
            "heart" | "hearts" | "hearth" | "calm" | "palm" | "psalm" | "guard" | "honest"
            | "honor" | "honour" => (klatt_vf(730.0, 1090.0, 2440.0, nasal), None),
            "laugh" | "laughs" | "half" | "calf" | "halve" | "lamb" | "castle" | "fasten" => {
                (klatt_vf(660.0, 1720.0, 2410.0, nasal), None)
            }
            "earth" | "earn" | "earns" | "learn" | "learns" | "heard" | "pearl" | "search"
            | "yearn" | "early" | "her" | "were" | "herb" | "word" | "work" | "world" | "worm"
            | "worse" | "worst" | "burn" | "turn" | "hurt" | "bird" | "first" | "girl" | "ture"
            | "sure" => (klatt_vf(475.0, 1330.0, 1640.0, nasal), None),
            "ear" | "ears" | "hear" | "hears" | "near" | "fear" | "fears" | "tear" | "tears"
            | "clear" | "year" | "years" | "dear" | "gear" | "beard" | "here" | "cheer"
            | "deer" | "peer" | "steer" | "sheer" | "pier" | "fierce" => (
                klatt_vf(395.0, 1940.0, 2550.0, nasal),
                Some(klatt_vf(475.0, 1330.0, 1640.0, nasal)),
            ),
            "bear" | "bears" | "pear" | "wear" | "wears" | "swear" | "air" | "fair" | "hair"
            | "pair" | "chair" | "stair" | "care" | "dare" | "share" | "stare" | "spare"
            | "there" | "where" | "their" | "heir" | "heirs" => (
                klatt_vf(525.0, 1810.0, 2480.0, nasal),
                Some(klatt_vf(475.0, 1330.0, 1640.0, nasal)),
            ),
            "the" | "tion" | "sion" | "ssion" | "cian" | "ous" => {
                (klatt_vf(495.0, 1350.0, 2420.0, nasal), None)
            }
            "listen" | "glisten" | "christen" | "whistle" | "thistle" | "bristle" | "guilt"
            | "build" | "built" | "hymn" => (klatt_vf(390.0, 1990.0, 2550.0, nasal), None),
            _ => return None,
        };
    Some(res)
}

/// Returns the first spoken primary vowel letter, skipping silent `u` in `quV`/`guV`.
#[must_use]
fn find_klatt_primary_vowel(s: &[u8]) -> u8 {
    let mut i = 0;
    while i < s.len() {
        let b = s[i];
        if b == b'u'
            && i > 0
            && matches!(s[i - 1], b'q' | b'g')
            && s.get(i + 1)
                .is_some_and(|&nx| matches!(nx, b'a' | b'e' | b'i' | b'o' | b'u' | b'y'))
        {
            i += 1;
            continue;
        }
        if matches!(b, b'a' | b'e' | b'i' | b'o' | b'u') {
            return b;
        }
        i += 1;
    }
    s.iter()
        .skip(1)
        .copied()
        .find(|&b| b == b'y')
        .unwrap_or(b'a')
}

/// Maps a syllable's primary vowel cluster to `(F1, F2, F3)` Peterson & Barney formant targets.
pub(in crate::dsp::vocal_synth) fn classify_vowel_formants(
    syllable: &str,
) -> (VowelFormants, Option<VowelFormants>) {
    let lower = syllable.trim().to_ascii_lowercase();
    let s = lower.as_bytes();
    let nasal =
        if s.ends_with(b"m") || s.ends_with(b"n") || s.ends_with(b"ng") || s.ends_with(b"mb") {
            0.35
        } else {
            0.0
        };
    if let Some(irreg) = lookup_klatt_irregular_vowel(&lower, nasal) {
        return irreg;
    }
    if lower.len() >= 4 && lower.ends_with("ous") {
        return (klatt_vf(495.0, 1350.0, 2420.0, 0.0), None);
    }
    if lower.ends_with("ture") || lower.ends_with("sure") {
        return (klatt_vf(475.0, 1330.0, 1640.0, 0.0), None);
    }
    if lower.contains("ai") || lower.contains("ay") || lower.contains("ei") || lower.contains("ey")
    {
        return (
            klatt_vf(530.0, 1840.0, 2480.0, nasal),
            Some(klatt_vf(390.0, 1990.0, 2550.0, nasal)),
        );
    }
    let final_y_diphthong = lower.ends_with('y')
        && !lower.starts_with('y')
        && lower.len() <= 3
        && !s
            .iter()
            .take(s.len().saturating_sub(1))
            .any(|&b| matches!(b, b'a' | b'e' | b'i' | b'o' | b'u'));
    if lower.contains("igh") || final_y_diphthong {
        return (
            klatt_vf(730.0, 1090.0, 2440.0, nasal),
            Some(klatt_vf(390.0, 1990.0, 2550.0, nasal)),
        );
    }
    if lower.ends_with("ow")
        && !matches!(
            lower.as_str(),
            "now" | "how" | "cow" | "vow" | "brow" | "wow" | "plow" | "allow"
        )
    {
        return (
            klatt_vf(450.0, 850.0, 2380.0, nasal),
            Some(klatt_vf(340.0, 880.0, 2280.0, nasal)),
        );
    }
    if lower.contains("ou") || lower.contains("ow") {
        return (
            klatt_vf(700.0, 1200.0, 2400.0, nasal),
            Some(klatt_vf(370.0, 950.0, 2240.0, nasal)),
        );
    }
    if lower.contains("oi") || lower.contains("oy") {
        return (
            klatt_vf(500.0, 880.0, 2350.0, nasal),
            Some(klatt_vf(390.0, 1990.0, 2550.0, nasal)),
        );
    }
    if lower.contains("ee") || lower.contains("ea") {
        return (klatt_vf(270.0, 2290.0, 3010.0, nasal), None);
    }
    if lower.contains("oo") {
        return (klatt_vf(300.0, 870.0, 2240.0, nasal), None);
    }
    if lower.contains("oh") || lower.contains("oa") || lower.ends_with('o') {
        return (
            klatt_vf(450.0, 850.0, 2380.0, nasal),
            Some(klatt_vf(340.0, 880.0, 2280.0, nasal)),
        );
    }
    if lower.contains("au")
        || lower.contains("aw")
        || lower.contains("alk")
        || lower.ends_with("all")
    {
        return (klatt_vf(520.0, 880.0, 2380.0, nasal), None);
    }
    if lower.contains("ah") || lower.contains("ar") || lower.contains("al") {
        return (klatt_vf(730.0, 1090.0, 2440.0, nasal), None);
    }
    if lower.contains("er") || lower.contains("ir") || lower.contains("ur") {
        return (klatt_vf(475.0, 1330.0, 1640.0, nasal), None);
    }

    let primary_vowel = find_klatt_primary_vowel(s);
    let closed_coda = s.len() >= 2
        && matches!(
            s.last(),
            Some(b't' | b'k' | b'p' | b'b' | b'd' | b'g' | b'm' | b'n' | b'x')
        );
    let formants = match primary_vowel {
        b'i' | b'y' => klatt_vf(390.0, 1990.0, 2550.0, nasal),
        b'e' => klatt_vf(530.0, 1840.0, 2480.0, nasal),
        b'o' => klatt_vf(500.0, 880.0, 2380.0, nasal),
        b'u' if closed_coda => klatt_vf(620.0, 1220.0, 2420.0, nasal),
        b'u' => klatt_vf(440.0, 1020.0, 2240.0, nasal),
        b'a' if closed_coda => klatt_vf(660.0, 1720.0, 2410.0, nasal),
        _ => klatt_vf(730.0, 1090.0, 2440.0, nasal),
    };
    (formants, None)
}

#[must_use]
fn has_initial_palatal_y_glide(syllable: &str) -> bool {
    let bytes = syllable.trim().as_bytes();
    bytes.first().is_some_and(|b| b.eq_ignore_ascii_case(&b'y'))
        && bytes
            .get(1)
            .is_some_and(|b| matches!(b.to_ascii_lowercase(), b'a' | b'e' | b'i' | b'o' | b'u'))
}

pub(in crate::dsp::vocal_synth) fn classify_onset_consonant(
    syllable: &str,
) -> Option<ConsonantProfile> {
    let lower = syllable.trim().to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let first = *bytes.first()?;
    if matches!(first, b'a' | b'e' | b'i' | b'o' | b'u')
        || has_initial_palatal_y_glide(&lower)
        || matches!(
            lower.as_str(),
            "hour" | "hours" | "honest" | "honor" | "honour" | "heir" | "heirs" | "herb"
        )
    {
        return None;
    }
    if matches!(
        lower.as_str(),
        "who" | "whose" | "whom" | "whole" | "wholly"
    ) {
        return Some(ConsonantProfile {
            burst_freq_hz: 1_550.0,
            noise_gain: 0.20,
            duration_frac: 0.08,
            voiced: false,
        });
    }
    if lower.starts_with("kn") || lower.starts_with("gn") || lower.starts_with("wr") {
        return Some(ConsonantProfile {
            burst_freq_hz: 1_100.0,
            noise_gain: 0.08,
            duration_frac: 0.04,
            voiced: true,
        });
    }
    if lower.starts_with("sh")
        || lower.starts_with("ch")
        || matches!(
            lower.as_str(),
            "tion" | "ssion" | "cian" | "ture" | "sure" | "sugar"
        )
    {
        return Some(ConsonantProfile {
            burst_freq_hz: 2_680.0,
            noise_gain: 0.28,
            duration_frac: 0.11,
            voiced: false,
        });
    }
    if lower.starts_with("th") {
        let voiced_th = matches!(
            lower.as_str(),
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
        );
        return Some(ConsonantProfile {
            burst_freq_hz: 2_900.0,
            noise_gain: 0.18,
            duration_frac: 0.08,
            voiced: voiced_th,
        });
    }
    if first == b'c' {
        let soft_c = bytes
            .get(1)
            .is_some_and(|&b| matches!(b, b'e' | b'i' | b'y'));
        return Some(if soft_c {
            ConsonantProfile {
                burst_freq_hz: 3_800.0,
                noise_gain: 0.26,
                duration_frac: 0.10,
                voiced: false,
            }
        } else {
            ConsonantProfile {
                burst_freq_hz: 2_150.0,
                noise_gain: 0.24,
                duration_frac: 0.06,
                voiced: false,
            }
        });
    }
    match first {
        b's' | b'z' => Some(ConsonantProfile {
            burst_freq_hz: 3_850.0,
            noise_gain: 0.26,
            duration_frac: 0.10,
            voiced: first == b'z',
        }),
        b'f' | b'v' => Some(ConsonantProfile {
            burst_freq_hz: 2_800.0,
            noise_gain: 0.20,
            duration_frac: 0.09,
            voiced: first == b'v',
        }),
        b'p' | b't' | b'k' | b'q' => Some(ConsonantProfile {
            burst_freq_hz: 2_250.0,
            noise_gain: 0.24,
            duration_frac: 0.055,
            voiced: false,
        }),
        b'b' | b'd' | b'g' => Some(ConsonantProfile {
            burst_freq_hz: 1_500.0,
            noise_gain: 0.16,
            duration_frac: 0.05,
            voiced: true,
        }),
        b'h' => Some(ConsonantProfile {
            burst_freq_hz: 1_750.0,
            noise_gain: 0.22,
            duration_frac: 0.08,
            voiced: false,
        }),
        _ => Some(ConsonantProfile {
            burst_freq_hz: 1_100.0,
            noise_gain: 0.08,
            duration_frac: 0.04,
            voiced: true,
        }),
    }
}

pub(in crate::dsp::vocal_synth) fn classify_coda_consonant(
    syllable: &str,
) -> Option<ConsonantProfile> {
    let bytes = syllable.as_bytes();
    if bytes.len() < 2 {
        return None;
    }
    if syllable.ends_with("sh") || syllable.ends_with("ch") {
        return Some(ConsonantProfile {
            burst_freq_hz: 2_650.0,
            noise_gain: 0.24,
            duration_frac: 0.09,
            voiced: false,
        });
    }
    if syllable.ends_with("ce") || syllable.ends_with("se") {
        return Some(ConsonantProfile {
            burst_freq_hz: 3_650.0,
            noise_gain: 0.22,
            duration_frac: 0.085,
            voiced: false,
        });
    }
    if syllable.ends_with("th") {
        return Some(ConsonantProfile {
            burst_freq_hz: 2_900.0,
            noise_gain: 0.16,
            duration_frac: 0.075,
            voiced: false,
        });
    }
    let last = *bytes.last()?;
    match last {
        b's' | b'z' | b'x' => Some(ConsonantProfile {
            burst_freq_hz: 3_650.0,
            noise_gain: 0.24,
            duration_frac: 0.09,
            voiced: last == b'z',
        }),
        b't' | b'k' | b'p' => Some(ConsonantProfile {
            burst_freq_hz: 2_350.0,
            noise_gain: 0.22,
            duration_frac: 0.055,
            voiced: false,
        }),
        b'f' | b'v' => Some(ConsonantProfile {
            burst_freq_hz: 2_700.0,
            noise_gain: 0.18,
            duration_frac: 0.07,
            voiced: last == b'v',
        }),
        b'd' | b'g' | b'b' => Some(ConsonantProfile {
            burst_freq_hz: 1_550.0,
            noise_gain: 0.12,
            duration_frac: 0.045,
            voiced: true,
        }),
        _ => None,
    }
}

const RESONATOR_DENORMAL_FLOOR: f32 = 1.0e-30;
const RESONATOR_FREQ_CACHE_EPS_HZ: f32 = 0.08;
const RESONATOR_BW_CACHE_EPS_HZ: f32 = 0.08;
const RESONATOR_SR_CACHE_EPS_HZ: f32 = 0.1;

#[inline]
#[must_use]
const fn flush_resonator_denormal(value: f32) -> f32 {
    if value.is_finite() && value.abs() >= RESONATOR_DENORMAL_FLOOR {
        value
    } else {
        0.0
    }
}

/// 2-pole / 2-zero unity-peak bandpass resonator (`H(z) = b0 * (1 - z^-2) / (1 + a1 z^-1 + a2 z^-2)`)
/// with exact biquad coefficient caching across slowly varying formant/fricative trajectories.
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::dsp::vocal_synth) struct FormantResonator {
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
    b0: f32,
    a1: f32,
    a2: f32,
    last_fc: f32,
    last_bw: f32,
    last_sr: f32,
}

impl FormantResonator {
    /// Clears delay-line history and invalidates cached biquad coefficients.
    #[inline]
    pub(in crate::dsp::vocal_synth) const fn reset(&mut self) {
        *self = Self {
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
            b0: 0.0,
            a1: 0.0,
            a2: 0.0,
            last_fc: 0.0,
            last_bw: 0.0,
            last_sr: 0.0,
        };
    }

    #[inline]
    pub(in crate::dsp::vocal_synth) fn process(
        &mut self,
        x: f32,
        freq_hz: f32,
        bw_hz: f32,
        sample_rate: f32,
    ) -> f32 {
        let sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate.max(1_000.0)
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        let x = flush_resonator_denormal(x);
        let freq_hz = if freq_hz.is_finite() { freq_hz } else { 70.0 };
        let bw_hz = if bw_hz.is_finite() {
            bw_hz.max(1.0)
        } else {
            80.0
        };
        let nyq_limit = sr * 0.43;
        if freq_hz >= sr * 0.46 {
            self.y1 = 0.0;
            self.y2 = 0.0;
            self.x2 = self.x1;
            self.x1 = x;
            self.last_fc = 0.0;
            self.last_bw = 0.0;
            self.last_sr = 0.0;
            return 0.0;
        }
        let clamped_f = freq_hz.clamp(70.0, nyq_limit);
        if (clamped_f - self.last_fc).abs() > RESONATOR_FREQ_CACHE_EPS_HZ
            || (bw_hz - self.last_bw).abs() > RESONATOR_BW_CACHE_EPS_HZ
            || (sr - self.last_sr).abs() > RESONATOR_SR_CACHE_EPS_HZ
        {
            let r = libm::expf(-core::f32::consts::PI * bw_hz / sr);
            let theta = core::f32::consts::TAU * clamped_f / sr;
            let a1 = -2.0 * r * libm::cosf(theta);
            let a2 = r * r;
            self.b0 = 0.5 * (1.0 - a2);
            self.a1 = a1;
            self.a2 = a2;
            self.last_fc = clamped_f;
            self.last_bw = bw_hz;
            self.last_sr = sr;
        }
        let y = flush_resonator_denormal(
            self.b0 * (x - self.x2) - self.a1 * self.y1 - self.a2 * self.y2,
        );
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

/// Unity-DC-gain Klatt cascade vocal-tract resonator with Nyquist gain guard (`> 0.35 * sr`)
/// and biquad coefficient caching eliminating redundant per-sample `expf`/`sincosf` calls.
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::dsp::vocal_synth) struct CascadeResonator {
    y1: f32,
    y2: f32,
    b0: f32,
    a1: f32,
    a2: f32,
    last_fc: f32,
    last_bw: f32,
    last_sr: f32,
}

impl CascadeResonator {
    #[inline]
    pub(in crate::dsp::vocal_synth) fn process(
        &mut self,
        x: f32,
        freq_hz: f32,
        bw_hz: f32,
        sample_rate: f32,
    ) -> f32 {
        let sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate.max(1_000.0)
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        let x = flush_resonator_denormal(x);
        let freq_hz = if freq_hz.is_finite() { freq_hz } else { 70.0 };
        let bw_hz = if bw_hz.is_finite() {
            bw_hz.max(1.0)
        } else {
            80.0
        };
        let bypass_start = 0.35 * sr;
        let bypass_span = (0.09 * sr).max(200.0);
        let active_mix = (1.0 - (freq_hz - bypass_start) / bypass_span).clamp(0.0, 1.0);
        if active_mix <= 1.0e-4 {
            self.y2 = self.y1;
            self.y1 = x;
            self.last_fc = 0.0;
            self.last_bw = 0.0;
            self.last_sr = 0.0;
            return x;
        }
        let clamped_f = freq_hz.clamp(70.0, sr * 0.41);
        let bw_eff = bw_hz + 0.25 * (clamped_f - 0.28 * sr).max(0.0);
        if (clamped_f - self.last_fc).abs() > RESONATOR_FREQ_CACHE_EPS_HZ
            || (bw_eff - self.last_bw).abs() > RESONATOR_BW_CACHE_EPS_HZ
            || (sr - self.last_sr).abs() > RESONATOR_SR_CACHE_EPS_HZ
        {
            let r = libm::expf(-core::f32::consts::PI * bw_eff / sr);
            let theta = core::f32::consts::TAU * clamped_f / sr;
            let (sin_t, cos_t) = libm::sincosf(theta);
            let a1 = -2.0 * r * cos_t;
            let a2 = r * r;
            let raw_b0 = 1.0 + a1 + a2;
            let peak_denom = ((1.0 - a2) * sin_t.max(0.08)).max(1.0e-4);
            self.b0 = raw_b0.min(14.0 * peak_denom);
            self.a1 = a1;
            self.a2 = a2;
            self.last_fc = clamped_f;
            self.last_bw = bw_eff;
            self.last_sr = sr;
        }
        let y = flush_resonator_denormal(self.b0 * x - self.a1 * self.y1 - self.a2 * self.y2);
        self.y2 = self.y1;
        self.y1 = y;
        flush_resonator_denormal(x + active_mix * (y - x))
    }
}

#[must_use]
fn compute_klatt_syllable_frame_counts(
    syllables: &[String],
    base_frames_per_syllable: usize,
) -> Vec<usize> {
    if syllables.is_empty() {
        return Vec::new();
    }
    let per_syl_cap = (MAX_KLATT_TOTAL_FRAMES / syllables.len()).max(1);
    let min_frames = MIN_KLATT_SYLLABLE_FRAMES.min(per_syl_cap);
    let raw_weights: Vec<f32> = syllables
        .iter()
        .map(|syl| {
            let (_, diphthong) = classify_vowel_formants(syl);
            let onset = classify_onset_consonant(syl);
            let coda = classify_coda_consonant(syl);
            let mut w = 0.82 + (syl.len().clamp(1, 6) as f32) * 0.06;
            if diphthong.is_some() {
                w += 0.14;
            }
            if onset.is_some() {
                w += 0.06;
            }
            if coda.is_some() {
                w += 0.08;
            }
            w
        })
        .collect();
    let mean_weight =
        (raw_weights.iter().copied().sum::<f32>() / (raw_weights.len().max(1) as f32)).max(0.1);
    raw_weights
        .iter()
        .map(|&w| {
            let scaled =
                MissingFloatExt::round((base_frames_per_syllable as f32) * (w / mean_weight));
            let count = if scaled.is_finite() && scaled > 0.0 {
                scaled as usize
            } else {
                base_frames_per_syllable
            };
            count.clamp(min_frames, per_syl_cap)
        })
        .collect()
}

struct KlattPhraseState {
    glottal_phase: f32,
    ensemble_phase_a: f32,
    ensemble_phase_b: f32,
    rng: fast_rands::StdRand,
    casc: [CascadeResonator; 4],
    res_f0: FormantResonator,
    res_par: [FormantResonator; 4],
    res_nasal: FormantResonator,
    res_cons: FormantResonator,
    choir_presence: KlattChoirPresenceState,
    glottal_lp: f32,
    f1_smooth: f32,
    f2_smooth: f32,
    f3_smooth: f32,
    coartic_alpha: f32,
}

impl KlattPhraseState {
    fn new(syllables: &[String], tract_scale: f32, sample_rate: f32) -> Self {
        let first_vowel = syllables.first().map_or((500.0, 1500.0, 2500.0), |s| {
            let (v, _) = classify_vowel_formants(s);
            (v.f1 * tract_scale, v.f2 * tract_scale, v.f3 * tract_scale)
        });
        Self {
            glottal_phase: 0.0,
            ensemble_phase_a: 0.23,
            ensemble_phase_b: 0.61,
            rng: fast_rands::StdRand::with_seed(0x4B4C_4154_545F_5631),
            casc: [CascadeResonator::default(); 4],
            res_f0: FormantResonator::default(),
            res_par: [FormantResonator::default(); 4],
            res_nasal: FormantResonator::default(),
            res_cons: FormantResonator::default(),
            choir_presence: KlattChoirPresenceState::default(),
            glottal_lp: 0.0,
            f1_smooth: first_vowel.0,
            f2_smooth: first_vowel.1,
            f3_smooth: first_vowel.2,
            coartic_alpha: 1.0 - libm::expf(-1.0 / (0.014 * sample_rate)),
        }
    }

    #[inline]
    fn step_consonant(
        &mut self,
        white: f32,
        t_norm: f32,
        coda_start_frac: f32,
        onset_cons: Option<ConsonantProfile>,
        coda_cons: Option<ConsonantProfile>,
        sample_rate: f32,
    ) -> (f32, f32) {
        if let Some(onset) = onset_cons
            && t_norm < onset.duration_frac
        {
            let env = libm::sinf((t_norm / onset.duration_frac) * core::f32::consts::PI);
            let sample = self
                .res_cons
                .process(white, onset.burst_freq_hz, 550.0, sample_rate)
                * onset.noise_gain
                * 0.65
                * env;
            let voiced = if onset.voiced {
                1.0
            } else {
                let r = t_norm / onset.duration_frac;
                r * r
            };
            (voiced, sample)
        } else if let Some(coda) = coda_cons
            && t_norm >= coda_start_frac
            && t_norm < 0.96
        {
            let span = (0.96 - coda_start_frac).max(0.02);
            let env = libm::sinf(((t_norm - coda_start_frac) / span) * core::f32::consts::PI);
            let sample = self
                .res_cons
                .process(white, coda.burst_freq_hz, 600.0, sample_rate)
                * coda.noise_gain
                * 0.60
                * env;
            (if coda.voiced { 1.0 } else { 0.30 }, sample)
        } else {
            (1.0, 0.0)
        }
    }

    #[inline]
    fn step_glottal_excitation(
        &mut self,
        voice: VoicePreset,
        (inst_f0, white, breathiness, voiced_gain, syl_env, sample_rate): (
            f32,
            f32,
            f32,
            f32,
            f32,
            f32,
        ),
    ) -> (f32, f32, f32) {
        self.glottal_phase += inst_f0 / sample_rate;
        self.glottal_phase -= MissingFloatExt::floor(self.glottal_phase);
        let mut glottal = rosenberg_glottal_pulse(self.glottal_phase);
        let (detune_a, detune_b, mix_main, mix_side) = match voice {
            VoicePreset::Choir => (1.0019, 0.9983, 0.56, 0.22),
            VoicePreset::Robot => (1.0, 1.0, 1.0, 0.0),
            _ => (1.0014, 0.9986, 0.72, 0.14),
        };
        if mix_side > 0.0 {
            self.ensemble_phase_a += (inst_f0 * detune_a) / sample_rate;
            self.ensemble_phase_a -= MissingFloatExt::floor(self.ensemble_phase_a);
            self.ensemble_phase_b += (inst_f0 * detune_b) / sample_rate;
            self.ensemble_phase_b -= MissingFloatExt::floor(self.ensemble_phase_b);
            glottal = mix_main * glottal
                + mix_side * rosenberg_glottal_pulse(self.ensemble_phase_a)
                + mix_side * rosenberg_glottal_pulse(self.ensemble_phase_b);
        }
        let tilt_hz = if voice == VoicePreset::Choir {
            KLATT_CHOIR_TILT_HZ
        } else {
            KLATT_SOLO_TILT_HZ
        };
        let tilt_alpha =
            (1.0 - libm::expf(-core::f32::consts::TAU * tilt_hz / sample_rate)).clamp(0.02, 0.78);
        self.glottal_lp += tilt_alpha * (glottal - self.glottal_lp);
        let pulse_mod = 0.5 + 0.5 * libm::sinf(self.glottal_phase * core::f32::consts::TAU);
        let aspiration = white * breathiness * pulse_mod * 0.25;
        (
            (self.glottal_lp * voiced_gain + aspiration) * syl_env,
            glottal,
            pulse_mod,
        )
    }

    #[inline]
    fn step_tract_sample(
        &mut self,
        voice: VoicePreset,
        (excitation, glottal, white, pulse_mod, cons_sample): (f32, f32, f32, f32, f32),
        (inst_f0, tract_scale, nasal_mix, breathiness, voiced_gain, syl_env, sample_rate): (
            f32,
            f32,
            f32,
            f32,
            f32,
            f32,
            f32,
        ),
    ) -> f32 {
        let f4_singer = 3_250.0 * tract_scale;
        let (bw1, bw2) = if voice == VoicePreset::Choir {
            (95.0, 130.0)
        } else {
            (75.0, 105.0)
        };
        let c1 = self.casc[0].process(excitation, self.f1_smooth, bw1, sample_rate);
        let c2 = self.casc[1].process(c1, self.f2_smooth, bw2, sample_rate);
        let c3 = self.casc[2].process(c2, self.f3_smooth, 150.0, sample_rate);
        let cascade_out = self.casc[3].process(c3, f4_singer, 200.0, sample_rate);

        let chest_f0 = self.res_f0.process(excitation, inst_f0, 85.0, sample_rate);
        let p_f1 = self.res_par[0].process(excitation, self.f1_smooth, bw1, sample_rate);
        let p_f2 = self.res_par[1].process(excitation, self.f2_smooth, bw2, sample_rate);
        let p_f3 = self.res_par[2].process(excitation, self.f3_smooth, 145.0, sample_rate);
        let p_f4 = self.res_par[3].process(excitation, f4_singer, 180.0, sample_rate);
        let out_nasal = if nasal_mix > 0.0 {
            self.res_nasal
                .process(excitation, 270.0 * tract_scale, 80.0, sample_rate)
                * nasal_mix
        } else {
            0.0
        };
        let (parallel_out, choir_air_and_sf) = if voice == VoicePreset::Choir {
            let cp = self.choir_presence.step(
                (glottal, white, pulse_mod),
                (tract_scale, breathiness, voiced_gain, syl_env, sample_rate),
            );
            (
                chest_f0 * 0.34 + p_f1 * 0.46 + p_f2 * 0.32 + p_f3 * 0.18 + p_f4 * 0.12 + out_nasal,
                cp,
            )
        } else {
            (
                chest_f0 * 0.28 + p_f1 * 0.44 + p_f2 * 0.42 + p_f3 * 0.26 + p_f4 * 0.14 + out_nasal,
                0.0,
            )
        };
        let vocal_out = cascade_out * 0.28 + parallel_out * 0.72 + choir_air_and_sf + cons_sample;
        libm::tanhf(vocal_out * 1.05) * 0.90
    }

    fn render_syllable(
        &mut self,
        syllable: &str,
        (syl_idx, total_syls, start_frame, frames_for_syl): (usize, usize, usize, usize),
        (voice, base_f0, tract_scale, breathiness, vibrato_cents, sample_rate): (
            VoicePreset,
            f32,
            f32,
            f32,
            f32,
            f32,
        ),
        pcm: &mut [f32],
    ) {
        let (vowel_start, vowel_end_opt) = classify_vowel_formants(syllable);
        let vowel_end = vowel_end_opt.unwrap_or(vowel_start);
        let y_glide = has_initial_palatal_y_glide(syllable);
        let onset_cons = classify_onset_consonant(syllable);
        let coda_cons = classify_coda_consonant(syllable);
        let onset_end_frac = onset_cons.map_or(0.0, |c| c.duration_frac);
        let coda_start_frac = 1.0 - coda_cons.map_or(0.0, |c| c.duration_frac) - 0.05;
        let attack_floor = if syl_idx == 0 { 0.0 } else { 0.58 };
        let release_floor = if syl_idx + 1 == total_syls { 0.0 } else { 0.62 };

        for local_i in 0..frames_for_syl {
            let t_norm = local_i as f32 / frames_for_syl as f32;
            let global_t = (start_frame + local_i) as f32 / sample_rate;
            let glide_t = ((t_norm - onset_end_frac) / (coda_start_frac - onset_end_frac).max(0.2))
                .clamp(0.0, 1.0);
            let mut tf1 = vowel_start.f1 + (vowel_end.f1 - vowel_start.f1) * glide_t;
            let mut tf2 = vowel_start.f2 + (vowel_end.f2 - vowel_start.f2) * glide_t;
            let mut tf3 = vowel_start.f3 + (vowel_end.f3 - vowel_start.f3) * glide_t;
            if y_glide && t_norm < 0.14 {
                let w = f32::midpoint(1.0, libm::cosf((t_norm / 0.14) * core::f32::consts::PI));
                tf1 = tf1 + (280.0 - tf1) * w;
                tf2 = tf2 + (2_220.0 - tf2) * w;
                tf3 = tf3 + (2_960.0 - tf3) * w;
            }
            self.f1_smooth += self.coartic_alpha * (tf1 * tract_scale - self.f1_smooth);
            self.f2_smooth += self.coartic_alpha * (tf2 * tract_scale - self.f2_smooth);
            self.f3_smooth += self.coartic_alpha * (tf3 * tract_scale - self.f3_smooth);

            let vib_env = ((t_norm - 0.18) / 0.35).clamp(0.0, 1.0);
            let vib_semitones = (vibrato_cents * 0.01 * vib_env)
                * libm::sinf(core::f32::consts::TAU * 5.4 * global_t);
            let inst_f0 = base_f0 * crate::fast_math::semitone_ratio(vib_semitones);
            let white = (fast_rands::Rand::next_float(&mut self.rng) * 2.0 - 1.0) as f32;
            let (voiced_gain, cons_sample) = self.step_consonant(
                white,
                t_norm,
                coda_start_frac,
                onset_cons,
                coda_cons,
                sample_rate,
            );
            let attack_env = if t_norm < 0.055 {
                let c = 0.5 * (1.0 - libm::cosf((t_norm / 0.055) * core::f32::consts::PI));
                attack_floor + (1.0 - attack_floor) * c
            } else {
                1.0
            };
            let release_env = if t_norm > 0.88 {
                let c = f32::midpoint(
                    1.0,
                    libm::cosf(((t_norm - 0.88) / 0.12).clamp(0.0, 1.0) * core::f32::consts::PI),
                );
                release_floor + (1.0 - release_floor) * c
            } else {
                1.0
            };
            let syl_env = attack_env * release_env;
            let (excitation, glottal, pulse_mod) = self.step_glottal_excitation(
                voice,
                (
                    inst_f0,
                    white,
                    breathiness,
                    voiced_gain,
                    syl_env,
                    sample_rate,
                ),
            );
            let sample = self.step_tract_sample(
                voice,
                (excitation, glottal, white, pulse_mod, cons_sample),
                (
                    inst_f0,
                    tract_scale,
                    vowel_start.nasal,
                    breathiness,
                    voiced_gain,
                    syl_env,
                    sample_rate,
                ),
            );
            pcm[start_frame + local_i] = if sample.is_finite() { sample } else { 0.0 };
        }
    }
}

/// Pure-Rust Fant-LF glottal-pulse + 5-formant Klatt cascade/parallel singing vocal synthesizer.
#[must_use]
pub fn synthesize_klatt_formant_phrase(
    config: &VocalSynthConfig,
    syllables: Vec<String>,
) -> SynthesizedVocal {
    let sample_rate = if config.sample_rate.is_finite() && config.sample_rate > 0.0 {
        config
            .sample_rate
            .clamp(MIN_KLATT_SAMPLE_RATE_HZ, MAX_KLATT_SAMPLE_RATE_HZ)
    } else {
        super::DEFAULT_VOCAL_SAMPLE_RATE
    };
    let syl_dur = if config.syllable_duration_secs.is_finite() {
        config
            .syllable_duration_secs
            .clamp(MIN_SYLLABLE_DURATION_SECS, MAX_SYLLABLE_DURATION_SECS)
    } else {
        super::DEFAULT_SYLLABLE_DURATION_SECS
    };
    let base_frames_per_syllable =
        ((syl_dur * sample_rate) as usize).clamp(MIN_KLATT_SYLLABLE_FRAMES, MAX_KLATT_TOTAL_FRAMES);
    let syllable_frame_counts =
        compute_klatt_syllable_frame_counts(&syllables, base_frames_per_syllable);
    let total_frames: usize = syllable_frame_counts
        .iter()
        .copied()
        .fold(0usize, usize::saturating_add)
        .clamp(1, MAX_KLATT_TOTAL_FRAMES);

    let raw_f0 = crate::theory::midi_to_freq(f64::from(config.base_midi)) as f32;
    let max_f0 = MAX_BASE_F0_HZ
        .min(sample_rate * NYQUIST_F0_FRAC)
        .max(MIN_BASE_F0_HZ);
    let base_f0 = if raw_f0.is_finite() && raw_f0 > 0.0 {
        raw_f0.clamp(MIN_BASE_F0_HZ, max_f0)
    } else {
        FALLBACK_C4_F0_HZ.min(max_f0)
    };
    let shift_semitones = if config.formant_shift_semitones.is_finite() {
        config
            .formant_shift_semitones
            .clamp(-MAX_FORMANT_SHIFT_SEMITONES, MAX_FORMANT_SHIFT_SEMITONES)
    } else {
        0.0
    };
    let raw_tract =
        config.voice.formant_scale() * crate::fast_math::semitone_ratio(shift_semitones);
    let tract_scale = if raw_tract.is_finite() {
        raw_tract.clamp(MIN_TRACT_SCALE, MAX_TRACT_SCALE)
    } else {
        1.0
    };
    let raw_breath = config
        .breathiness_override
        .unwrap_or_else(|| config.voice.breathiness());
    let breathiness = if raw_breath.is_finite() {
        raw_breath.clamp(0.0, 1.0)
    } else {
        config.voice.breathiness().clamp(0.0, 1.0)
    };
    let raw_vib = config.voice.vibrato_depth_cents();
    let vibrato_cents = if raw_vib.is_finite() { raw_vib } else { 0.0 };

    let mut pcm = vec![0.0_f32; total_frames];
    let mut slices = Vec::with_capacity(syllables.len());
    let mut state = KlattPhraseState::new(&syllables, tract_scale, sample_rate);
    let mut cursor_frame: usize = 0;

    for (syl_idx, syllable) in syllables.iter().enumerate() {
        let remaining_frames = total_frames.saturating_sub(cursor_frame);
        let frames_for_syl = syllable_frame_counts[syl_idx].min(remaining_frames);
        let start_frame = cursor_frame;
        let end_frame = start_frame + frames_for_syl;
        cursor_frame = end_frame;
        slices.push((
            start_frame as f32 / total_frames as f32,
            end_frame as f32 / total_frames as f32,
        ));
        if frames_for_syl > 0 {
            state.render_syllable(
                syllable,
                (syl_idx, syllables.len(), start_frame, frames_for_syl),
                (
                    config.voice,
                    base_f0,
                    tract_scale,
                    breathiness,
                    vibrato_cents,
                    sample_rate,
                ),
                &mut pcm,
            );
        }
    }

    sung_syllables::remove_dc_slice_in_place(&mut pcm, sample_rate);
    SynthesizedVocal {
        pcm,
        sample_rate,
        channels: 1,
        base_midi: config.base_midi,
        slices,
        syllables,
    }
}

/// Zero-mean, $C^1$-continuous crisp Fant-LF glottal flow pulse (`0` step discontinuities,
/// exact analytic mean `0.5 * 0.44 + 0.375 * 0.045 = 0.236875` subtracted for zero DC offset,
/// with crisp return phase exciting `F2..F4` cleanly).
#[inline]
pub(in crate::dsp::vocal_synth) fn rosenberg_glottal_pulse(phase: f32) -> f32 {
    const PEAK_PHASE: f32 = 0.44;
    const CLOSE_PHASE: f32 = 0.485;
    const EXACT_DC_MEAN: f32 = 0.236_875;
    let p = phase - MissingFloatExt::floor(phase);
    let raw = if p < PEAK_PHASE {
        0.5 * (1.0 - libm::cosf(core::f32::consts::PI * (p / PEAK_PHASE)))
    } else if p < CLOSE_PHASE {
        let u = (p - PEAK_PHASE) / (CLOSE_PHASE - PEAK_PHASE);
        let c = f32::midpoint(1.0, libm::cosf(core::f32::consts::PI * u));
        c * c
    } else {
        0.0
    };
    let centered = (raw - EXACT_DC_MEAN) * 1.52;
    let h1 = libm::sinf(p * core::f32::consts::TAU);
    let h2 = libm::sinf(p * 2.0 * core::f32::consts::TAU);
    centered * 0.76 + h1 * 0.16 + h2 * 0.08
}
