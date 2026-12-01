//! Japanese Hepburn & Kunrei-shiki mora-to-Klatt `formant_v6` articulatory mapping (`#formant`/`#choir`).
//!
//! Renders Standard Japanese's 5 pure monophthong vowels (`A`, `I`, compressed `U = [335, 1180, 2320]`,
//! `E`, `O = [465, 890, 2360]`), alveolar `/ts/` affricates, palatal `CjV` onglides (`ky, gy, ny, hy,
//! fy, by, py, my, ry`), crisp `20 ms` alveolar flap `R`, soft bilabial `/ɸ/` (`fu`/`hu`), pure `AH`
//! glottal aspirate `H`, full-note moraic nasal `ん` (`n`/`nn`), and unreleased geminate sokuon (`っ`).

use super::{
    japanese_mora::{
        JapaneseCoda, JapaneseMora, JapaneseOnset, JapaneseVowel, has_romaji_macron,
        is_japanese_romaji_phrase, parse_japanese_mora,
    },
    phonology::{
        BACK_ROUNDED_PARALLEL, ConsonantArticulation, ConsonantManner, ConsonantPlace,
        DEFAULT_DIPHTHONG_START_FRAC, FRONT_HIGH_PARALLEL, FRONT_MID_PARALLEL, FiveFormantTarget,
        OPEN_CENTRAL_PARALLEL, VELAR_MID_BURST, alveolar_affricate, alveolar_coda_sibilant,
        alveolar_sibilant_onset, coda_unvoiced_stop, glottal_aspirate_onset,
        liquid_glide_articulation, nasal_articulation, postalveolar_sibilant_onset,
        soft_labiodental_fricative, unvoiced_palatal_affricate, unvoiced_plosive,
        voiced_palatal_affricate, voiced_plosive, vowel_aa, vowel_iy,
    },
    phonology_clusters::{FormantSyllablePlan, condition_velar_onset_burst},
};

/// Duration of Japanese alveolar tap `/ɾ/` (`20 ms`).
const JP_ALVEOLAR_TAP_SEC: f32 = 0.020;

/// Returns `true` when a `#formant` note list should be rendered with Japanese mora phonology.
///
/// Multi-mora phrases delegate directly to [`is_japanese_romaji_phrase`]; isolated single-note
/// tokens activate Japanese mora mode only when they carry an unambiguous Japanese phonological cue
/// (palatalized `CjV`, `/ts/` affricate, `dzu`/`dzi`, macron `ā/ī/ū/ē/ō`, or `nn`) so isolated
/// single-syllable English probes (`"yo"`, `"ka"`, `"ta"`, `"da"`) preserve English targets.
#[must_use]
pub(super) fn should_use_japanese_formant_phonology(tokens: &[&str]) -> bool {
    if !is_japanese_romaji_phrase(tokens) {
        return false;
    }
    let mut count = 0_usize;
    let mut single_tok = "";
    for &raw in tokens {
        let t = raw.trim();
        if !t.is_empty() && t != "_" {
            single_tok = t;
            count += 1;
            if count >= 2 {
                return true;
            }
        }
    }
    if count == 0 {
        return false;
    }
    if has_romaji_macron(single_tok) {
        return true;
    }
    let lower = single_tok.to_ascii_lowercase();
    if lower == "nn" || lower.starts_with("dz") {
        return true;
    }
    parse_japanese_mora(single_tok, None)
        .is_some_and(|m| m.palatalized || matches!(m.onset, JapaneseOnset::Ts) || m.long_vowel)
}

/// Pure monophthong 5-formant vowel targets of Standard Japanese (`/a, i, ɯ, e, o/`).
#[must_use]
pub(super) const fn japanese_monophthong_target(
    vowel: JapaneseVowel,
    nasal: f32,
) -> FiveFormantTarget {
    match vowel {
        JapaneseVowel::A => vowel_aa(nasal),
        JapaneseVowel::I => vowel_iy(nasal),
        JapaneseVowel::U => FiveFormantTarget::new(
            [335.0, 1_180.0, 2_320.0, 3_320.0, 3_980.0],
            [66.0, 110.0, 186.0, 270.0, 350.0],
            FRONT_MID_PARALLEL,
            nasal,
        ),
        JapaneseVowel::E => FiveFormantTarget::new(
            [495.0, 1_880.0, 2_540.0, 3_370.0, 4_030.0],
            [72.0, 116.0, 190.0, 270.0, 350.0],
            FRONT_HIGH_PARALLEL,
            nasal,
        ),
        JapaneseVowel::O => FiveFormantTarget::new(
            [465.0, 890.0, 2_360.0, 3_250.0, 3_920.0],
            [72.0, 104.0, 186.0, 270.0, 350.0],
            BACK_ROUNDED_PARALLEL,
            nasal,
        ),
    }
}

#[must_use]
const fn japanese_bilabial_fricative() -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::FricativeSoft,
        place: ConsonantPlace::Bilabial,
        voiced: false,
        nominal_sec: 0.054,
        max_note_frac: 0.21,
        primary_freq_hz: 1_450.0,
        secondary_freq_hz: 6_800.0,
        bandwidth_hz: 2_050.0,
        level: 0.17,
    }
}

#[must_use]
const fn japanese_onset_articulation(
    onset: JapaneseOnset,
    is_particle_wo: bool,
) -> Option<ConsonantArticulation> {
    if is_particle_wo {
        return None;
    }
    match onset {
        JapaneseOnset::None => None,
        JapaneseOnset::K => Some(unvoiced_plosive(
            ConsonantPlace::Velar,
            0.056,
            VELAR_MID_BURST,
            0.27,
        )),
        JapaneseOnset::G => Some(voiced_plosive(ConsonantPlace::Velar, 1_540.0, 0.15)),
        JapaneseOnset::S => Some(alveolar_sibilant_onset(false)),
        JapaneseOnset::Z => Some(alveolar_sibilant_onset(true)),
        JapaneseOnset::Sh => Some(postalveolar_sibilant_onset(false)),
        JapaneseOnset::J => Some(voiced_palatal_affricate(0.040, 0.16, 0.16)),
        JapaneseOnset::T => Some(unvoiced_plosive(
            ConsonantPlace::Alveolar,
            0.052,
            (4_150.0, 6_250.0, 1_200.0),
            0.26,
        )),
        JapaneseOnset::D => Some(voiced_plosive(ConsonantPlace::Alveolar, 2_550.0, 0.16)),
        JapaneseOnset::Ch => Some(unvoiced_palatal_affricate(0.056, 0.21, 0.36)),
        JapaneseOnset::Ts => Some(alveolar_affricate(false, 0.056, 0.22, 0.40)),
        JapaneseOnset::N => Some(nasal_articulation(ConsonantPlace::Alveolar, 0.040, 0.16)),
        JapaneseOnset::M => Some(nasal_articulation(ConsonantPlace::Bilabial, 0.042, 0.17)),
        JapaneseOnset::H => Some(glottal_aspirate_onset(0.060)),
        JapaneseOnset::F => Some(japanese_bilabial_fricative()),
        JapaneseOnset::B => Some(voiced_plosive(ConsonantPlace::Bilabial, 980.0, 0.14)),
        JapaneseOnset::P => Some(unvoiced_plosive(
            ConsonantPlace::Bilabial,
            0.046,
            (760.0, 1_360.0, 680.0),
            0.23,
        )),
        JapaneseOnset::Y => Some(liquid_glide_articulation(ConsonantPlace::Palatal, 0.038)),
        JapaneseOnset::R => {
            let mut tap = liquid_glide_articulation(ConsonantPlace::Alveolar, JP_ALVEOLAR_TAP_SEC);
            tap.max_note_frac = 0.12;
            Some(tap)
        }
        JapaneseOnset::W => Some(liquid_glide_articulation(ConsonantPlace::LabialW, 0.038)),
        JapaneseOnset::V => Some(soft_labiodental_fricative(true, 0.042, 0.16, 0.10)),
    }
}

/// Converts a parsed [`JapaneseMora`] into a zero-allocation [`FormantSyllablePlan`].
#[must_use]
pub(super) fn formant_plan_from_japanese_mora(
    mora: JapaneseMora,
    raw_token: &str,
    next_first_byte: Option<u8>,
) -> FormantSyllablePlan {
    let Some(vowel) = mora.vowel else {
        let nasal_posture = FiveFormantTarget::new(
            [290.0, 1_140.0, 2_320.0, 3_280.0, 3_950.0],
            [70.0, 120.0, 195.0, 275.0, 355.0],
            OPEN_CENTRAL_PARALLEL,
            0.85,
        );
        return FormantSyllablePlan {
            onset: None,
            onset_glide: None,
            nucleus: nasal_posture,
            offglide: None,
            diphthong_start_frac: DEFAULT_DIPHTHONG_START_FRAC,
            pre_coda: None,
            coda: None,
            unreleased_stop: false,
            coda_tap_scale: 1.0,
            moraic_nasal_only: true,
        };
    };

    let has_nasal_coda = matches!(mora.coda, JapaneseCoda::MoraicNasal);
    let nucleus = japanese_monophthong_target(vowel, if has_nasal_coda { 0.24 } else { 0.0 });
    let is_particle_wo = raw_token.trim().eq_ignore_ascii_case("wo");
    let mut onset = japanese_onset_articulation(mora.onset, is_particle_wo);
    condition_velar_onset_burst(&mut onset, nucleus);

    let onset_glide = (mora.palatalized
        && !matches!(
            mora.onset,
            JapaneseOnset::None | JapaneseOnset::Sh | JapaneseOnset::Ch | JapaneseOnset::J
        ))
    .then_some(ConsonantPlace::Palatal);

    let (coda, unreleased_stop, coda_tap_scale) = match mora.coda {
        JapaneseCoda::Open => (None, false, 1.0),
        JapaneseCoda::MoraicNasal => {
            let nasal_place = match next_first_byte {
                Some(b'p' | b'b' | b'm') => ConsonantPlace::Bilabial,
                Some(b't' | b'd' | b'n' | b'r' | b'c' | b's' | b'z' | b'j') => {
                    ConsonantPlace::Alveolar
                }
                _ => ConsonantPlace::Velar,
            };
            (
                Some(nasal_articulation(nasal_place, 0.062, 0.25)),
                false,
                1.0,
            )
        }
        JapaneseCoda::GeminateStop(b's') => (Some(alveolar_coda_sibilant(false)), false, 1.0),
        JapaneseCoda::GeminateStop(c) => {
            let stop_place = match c {
                b'p' => ConsonantPlace::Bilabial,
                b'k' => ConsonantPlace::Velar,
                _ => ConsonantPlace::Alveolar,
            };
            let mut sokuon = coda_unvoiced_stop(stop_place, (2_200.0, 3_600.0), 0.0);
            sokuon.nominal_sec = 0.056;
            sokuon.max_note_frac = 0.30;
            (Some(sokuon), true, 0.0)
        }
    };

    FormantSyllablePlan {
        onset,
        onset_glide,
        nucleus,
        offglide: None,
        diphthong_start_frac: DEFAULT_DIPHTHONG_START_FRAC,
        pre_coda: None,
        coda,
        unreleased_stop,
        coda_tap_scale,
        moraic_nasal_only: false,
    }
}
