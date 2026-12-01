//! Zero-allocation English & palatal onset-cluster and two-stage coda-cluster decomposition
//! for the Klatt `formant_v6` singing engine (`Voice(model: #formant)`).

#[cfg(any(feature = "std", test))]
use super::phonology::SyllablePhonology;
use super::phonology::{
    ConsonantArticulation, ConsonantManner, ConsonantPlace, DEFAULT_DIPHTHONG_START_FRAC,
    FiveFormantTarget, VELAR_BACK_BURST, VELAR_BACK_F2_SPLIT_HZ, VELAR_FRONT_BURST,
    VELAR_MID_BURST, VELAR_MID_F2_SPLIT_HZ, alveolar_affricate, alveolar_coda_sibilant,
    classify_onset_articulation, classify_single_coda_letter, classify_syllable_vowel_with_timing,
    coda_alveolar_t_stop, coda_unvoiced_stop, coda_voiced_stop, dental_fricative,
    effective_coda_stem, has_silent_b_coda, has_silent_l_coda, has_silent_n_after_m,
    is_ascii_vowel, is_voiced_plural_stem, liquid_glide_articulation, nasal_articulation,
    postalveolar_sibilant_coda, soft_labiodental_fricative, unvoiced_palatal_affricate,
    voiced_palatal_affricate, vowel_aa,
};

#[must_use]
fn is_open_vowel_word(clean: &str) -> bool {
    if matches!(
        clean,
        "oh" | "ah"
            | "aah"
            | "yeah"
            | "yea"
            | "eh"
            | "ee"
            | "oo"
            | "ooh"
            | "through"
            | "though"
            | "although"
            | "dough"
            | "bough"
            | "plough"
            | "two"
            | "who"
            | "high"
            | "sigh"
            | "nigh"
            | "thigh"
            | "weigh"
            | "neigh"
            | "sleigh"
    ) {
        return true;
    }
    clean.ends_with("ow")
        || clean.ends_with("ay")
        || clean.ends_with("ey")
        || clean.ends_with("oy")
        || clean.ends_with("uy")
        || clean.ends_with('y')
}

/// Complete zero-allocation articulatory plan for one `#formant` / `#choir` sung syllable,
/// extending [`SyllablePhonology`] with sonorant onset clusters, two-stage codas, geminate
/// suppression, and preconsonantal coda stop softening.
#[derive(Debug, Clone, Copy)]
pub struct FormantSyllablePlan {
    pub onset: Option<ConsonantArticulation>,
    pub onset_glide: Option<ConsonantPlace>,
    pub nucleus: FiveFormantTarget,
    pub offglide: Option<FiveFormantTarget>,
    pub diphthong_start_frac: f32,
    pub pre_coda: Option<ConsonantArticulation>,
    pub coda: Option<ConsonantArticulation>,
    pub unreleased_stop: bool,
    pub coda_tap_scale: f32,
    pub moraic_nasal_only: bool,
}

impl FormantSyllablePlan {
    /// Constructs a pure monophthong vowel plan with zero consonant segments.
    #[must_use]
    pub const fn pure_vowel(nucleus: FiveFormantTarget) -> Self {
        Self {
            onset: None,
            onset_glide: None,
            nucleus,
            offglide: None,
            diphthong_start_frac: DEFAULT_DIPHTHONG_START_FRAC,
            pre_coda: None,
            coda: None,
            unreleased_stop: false,
            coda_tap_scale: 1.0,
            moraic_nasal_only: false,
        }
    }

    /// Projects onto the base 4-field `SyllablePhonology` shared with `nsf_singer`.
    #[cfg(any(feature = "std", test))]
    #[must_use]
    pub const fn as_base_phonology(self) -> SyllablePhonology {
        SyllablePhonology {
            onset: self.onset,
            nucleus: self.nucleus,
            offglide: self.offglide,
            coda: self.coda,
        }
    }
}

/// Extracts optional post-onset voiced sonorant glide (`/l, ɹ, w, m, n, j/`) for CC/CCC clusters.
#[must_use]
pub(super) fn classify_onset_glide(clean: &str) -> Option<ConsonantPlace> {
    let bytes = clean.as_bytes();
    if bytes.len() < 3 {
        return None;
    }
    if clean.starts_with("spl") || clean.starts_with("scl") {
        return Some(ConsonantPlace::LateralClear);
    }
    if clean.starts_with("spr")
        || clean.starts_with("str")
        || clean.starts_with("scr")
        || clean.starts_with("thr")
        || clean.starts_with("shr")
        || clean.starts_with("chr")
        || clean.starts_with("phr")
    {
        return Some(ConsonantPlace::Retroflex);
    }
    if clean.starts_with("squ") || clean.starts_with("thw") {
        return Some(ConsonantPlace::LabialW);
    }
    if clean == "choir" || clean == "choirs" {
        return Some(ConsonantPlace::LabialW);
    }
    let prefix2 = &bytes[..2];
    match prefix2 {
        b"bl" | b"cl" | b"fl" | b"gl" | b"pl" | b"sl" => return Some(ConsonantPlace::LateralClear),
        b"br" | b"cr" | b"dr" | b"fr" | b"gr" | b"pr" | b"tr" => {
            return Some(ConsonantPlace::Retroflex);
        }
        b"sw" | b"tw" | b"qu" | b"dw" | b"gw" => return Some(ConsonantPlace::LabialW),
        b"sm" => return Some(ConsonantPlace::Bilabial),
        b"sn" => return Some(ConsonantPlace::Alveolar),
        b"ky" | b"gy" | b"ny" | b"hy" | b"by" | b"py" | b"my" | b"ry" | b"fy"
            if is_ascii_vowel(bytes[2])
                && !(bytes[2] == b'e'
                    && (bytes.len() == 3 || (bytes.len() == 4 && bytes[3] == b's'))) =>
        {
            return Some(ConsonantPlace::Palatal);
        }
        _ => {}
    }
    None
}

#[inline]
#[must_use]
const fn alveolar_cluster_sibilant() -> ConsonantArticulation {
    alveolar_coda_sibilant(false)
}

#[must_use]
fn classify_silent_or_digraph_coda(
    clean: &str,
) -> Option<(Option<ConsonantArticulation>, Option<ConsonantArticulation>)> {
    let sib_s = alveolar_cluster_sibilant();
    let sib_z = alveolar_coda_sibilant(true);
    let dark_l = liquid_glide_articulation(ConsonantPlace::LateralDark, 0.052);
    let lab_m = nasal_articulation(ConsonantPlace::Bilabial, 0.066, 0.24);
    let alv_n = nasal_articulation(ConsonantPlace::Alveolar, 0.060, 0.22);

    // Silent `t` in `-stle` (`castle, whistle, hustle, wrestle`) and `-sten` (`listen, fasten`).
    if clean.ends_with("stle") {
        return Some((Some(sib_s), Some(dark_l)));
    }
    if clean.ends_with("stles") {
        return Some((Some(dark_l), Some(sib_z)));
    }
    if clean == "subtle" {
        return Some((Some(coda_alveolar_t_stop()), Some(dark_l)));
    }
    if clean.ends_with("sten") {
        return Some((
            Some(sib_s),
            Some(nasal_articulation(ConsonantPlace::Alveolar, 0.054, 0.20)),
        ));
    }
    if matches!(clean, "soften" | "often") {
        return Some((
            Some(soft_labiodental_fricative(false, 0.042, 0.15, 0.15)),
            Some(nasal_articulation(ConsonantPlace::Alveolar, 0.054, 0.20)),
        ));
    }
    // Silent `b` after `m` (`climb, lamb, comb, tomb`) and before `t` (`doubt, debt`).
    if has_silent_b_coda(clean) {
        return if clean.ends_with('s') {
            Some((
                Some(nasal_articulation(ConsonantPlace::Bilabial, 0.050, 0.18)),
                Some(sib_z),
            ))
        } else {
            Some((None, Some(lab_m)))
        };
    }
    if matches!(clean, "doubt" | "debt") {
        return Some((None, Some(coda_alveolar_t_stop())));
    }
    if matches!(clean, "doubts" | "debts") {
        return Some((None, Some(alveolar_affricate(false, 0.050, 0.18, 0.40))));
    }
    // Silent `n` after `m` (`hymn, autumn, column, solemn, damn, condemn`).
    if has_silent_n_after_m(clean) {
        return Some((None, Some(lab_m)));
    }
    if matches!(clean, "hymns" | "autumns" | "columns") {
        return Some((
            Some(nasal_articulation(ConsonantPlace::Bilabial, 0.050, 0.18)),
            Some(sib_z),
        ));
    }
    // Silent `g` before `n` (`sign, align, design, reign, foreign`).
    if clean.ends_with("gn") && clean.len() >= 4 {
        return Some((None, Some(alv_n)));
    }
    if clean.ends_with("gns") && clean.len() >= 5 {
        return Some((
            Some(nasal_articulation(ConsonantPlace::Alveolar, 0.048, 0.18)),
            Some(sib_z),
        ));
    }
    // Silent `s` in `aisle, isle, island`.
    if matches!(clean, "aisle" | "isle") {
        return Some((
            None,
            Some(liquid_glide_articulation(
                ConsonantPlace::LateralDark,
                0.058,
            )),
        ));
    }
    if matches!(clean, "aisles" | "isles") {
        return Some((Some(dark_l), Some(sib_z)));
    }
    // `gh -> /f/` (`rough, tough, enough, laugh, cough, trough`).
    if matches!(
        clean,
        "rough" | "tough" | "enough" | "laugh" | "cough" | "trough"
    ) {
        return Some((
            None,
            Some(soft_labiodental_fricative(false, 0.044, 0.16, 0.15)),
        ));
    }
    if matches!(clean, "laughs" | "coughs") {
        return Some((
            Some(soft_labiodental_fricative(false, 0.042, 0.15, 0.15)),
            Some(sib_s),
        ));
    }
    // Silent `-ue` in `-gue` / `-que` (`tongue, league, vague, rogue, unique`).
    if clean == "tongue" {
        return Some((
            None,
            Some(nasal_articulation(ConsonantPlace::Velar, 0.060, 0.22)),
        ));
    }
    if clean == "tongues" {
        return Some((
            Some(nasal_articulation(ConsonantPlace::Velar, 0.048, 0.18)),
            Some(sib_z),
        ));
    }
    if clean.ends_with("gue") && clean.len() >= 5 {
        return Some((
            None,
            Some(coda_voiced_stop(
                ConsonantPlace::Velar,
                (1_450.0, 2_450.0),
                0.15,
            )),
        ));
    }
    if clean.ends_with("que") && clean.len() >= 5 {
        return Some((
            None,
            Some(coda_unvoiced_stop(
                ConsonantPlace::Velar,
                (1_680.0, 2_950.0),
                0.19,
            )),
        ));
    }
    // Unstressed `-ous` suffix -> crisp unvoiced `/s/`.
    if clean.ends_with("ous") {
        return Some((None, Some(sib_s)));
    }
    // Silent-`l` plural codas (`walks, talks, folks, yolks, calms, palms, alms, halves, calves`).
    if has_silent_l_coda(clean) && clean.ends_with('s') {
        if clean.ends_with("lks") {
            return Some((
                Some(coda_unvoiced_stop(
                    ConsonantPlace::Velar,
                    (1_680.0, 2_950.0),
                    0.16,
                )),
                Some(sib_s),
            ));
        }
        if clean.ends_with("lms") {
            return Some((
                Some(nasal_articulation(ConsonantPlace::Bilabial, 0.050, 0.18)),
                Some(sib_z),
            ));
        }
        if clean.ends_with("lves") {
            return Some((
                Some(soft_labiodental_fricative(true, 0.040, 0.14, 0.09)),
                Some(sib_z),
            ));
        }
    }
    // Greek `ch -> /k/` coda (`ache, aches, epoch, stomach`).
    if matches!(clean, "ache" | "epoch" | "stomach") {
        return Some((
            None,
            Some(coda_unvoiced_stop(
                ConsonantPlace::Velar,
                (1_680.0, 2_950.0),
                0.19,
            )),
        ));
    }
    if clean == "aches" {
        return Some((
            Some(coda_unvoiced_stop(
                ConsonantPlace::Velar,
                (1_680.0, 2_950.0),
                0.16,
            )),
            Some(sib_s),
        ));
    }
    None
}

#[must_use]
fn classify_special_e_ending(
    clean: &str,
) -> Option<(Option<ConsonantArticulation>, Option<ConsonantArticulation>)> {
    if clean.ends_with("lves") && !has_silent_l_coda(clean) {
        return Some((
            Some(liquid_glide_articulation(
                ConsonantPlace::LateralDark,
                0.048,
            )),
            Some(alveolar_coda_sibilant(true)),
        ));
    }
    if clean.ends_with("ves") && clean.len() >= 4 {
        return Some((
            Some(soft_labiodental_fricative(true, 0.040, 0.14, 0.09)),
            Some(alveolar_coda_sibilant(true)),
        ));
    }
    if clean.ends_with("dge") {
        return Some((None, Some(voiced_palatal_affricate(0.044, 0.16, 0.16))));
    }
    if clean.ends_with("nge") {
        return Some((
            Some(nasal_articulation(ConsonantPlace::Alveolar, 0.044, 0.16)),
            Some(voiced_palatal_affricate(0.040, 0.15, 0.15)),
        ));
    }
    if clean.ends_with("rge") {
        return Some((
            Some(liquid_glide_articulation(ConsonantPlace::Retroflex, 0.042)),
            Some(voiced_palatal_affricate(0.040, 0.15, 0.15)),
        ));
    }
    if clean.ends_with("ge") && clean.len() >= 3 {
        return Some((None, Some(voiced_palatal_affricate(0.044, 0.16, 0.16))));
    }
    if clean.ends_with("nce") || clean.ends_with("nse") {
        return Some((
            Some(nasal_articulation(ConsonantPlace::Alveolar, 0.044, 0.16)),
            Some(alveolar_coda_sibilant(false)),
        ));
    }
    if clean.ends_with("rce") || clean.ends_with("rse") {
        return Some((
            Some(liquid_glide_articulation(ConsonantPlace::Retroflex, 0.042)),
            Some(alveolar_coda_sibilant(false)),
        ));
    }
    if clean.ends_with("lve") && !has_silent_l_coda(clean) {
        return Some((
            Some(liquid_glide_articulation(
                ConsonantPlace::LateralDark,
                0.048,
            )),
            Some(soft_labiodental_fricative(true, 0.040, 0.14, 0.09)),
        ));
    }
    if clean.ends_with("lse") && !has_silent_l_coda(clean) {
        return Some((
            Some(liquid_glide_articulation(
                ConsonantPlace::LateralDark,
                0.048,
            )),
            Some(alveolar_coda_sibilant(false)),
        ));
    }
    if clean.ends_with("ce") || clean.ends_with("se") {
        let voiced_z = clean.ends_with("se")
            && matches!(
                clean,
                "rise"
                    | "rose"
                    | "close"
                    | "chose"
                    | "lose"
                    | "whose"
                    | "these"
                    | "those"
                    | "wise"
                    | "ease"
                    | "tease"
                    | "please"
                    | "breeze"
                    | "phase"
                    | "praise"
                    | "raise"
                    | "cause"
                    | "pause"
                    | "noise"
                    | "poise"
                    | "choose"
                    | "muse"
                    | "fuse"
            );
        return Some((None, Some(alveolar_coda_sibilant(voiced_z))));
    }
    // Silent-`e` + plural `-s` (`homes, flames, shines, stones, miles, waves, fires, cares`).
    if clean.len() >= 5
        && clean.ends_with("es")
        && !clean.ends_with("ses")
        && !clean.ends_with("ces")
        && !clean.ends_with("zes")
        && !clean.ends_with("ges")
        && !clean.ends_with("shes")
        && !clean.ends_with("ches")
        && !clean.ends_with("xes")
        && !clean.ends_with("ies")
        && !matches!(
            clean,
            "goes" | "does" | "toes" | "foes" | "woes" | "shoes" | "blues" | "clues" | "eyes"
        )
    {
        let prev_c = clean.as_bytes()[clean.len() - 3];
        let sib_z = alveolar_coda_sibilant(true);
        let sib_s = alveolar_cluster_sibilant();
        let plural_pair = match prev_c {
            b'm' => Some((
                nasal_articulation(ConsonantPlace::Bilabial, 0.050, 0.18),
                sib_z,
            )),
            b'n' => Some((
                nasal_articulation(ConsonantPlace::Alveolar, 0.048, 0.18),
                sib_z,
            )),
            b'l' => Some((
                liquid_glide_articulation(ConsonantPlace::LateralDark, 0.048),
                sib_z,
            )),
            b'r' => Some((
                liquid_glide_articulation(ConsonantPlace::Retroflex, 0.044),
                sib_z,
            )),
            b'd' => return Some((None, Some(alveolar_affricate(true, 0.048, 0.17, 0.24)))),
            b't' => return Some((None, Some(alveolar_affricate(false, 0.050, 0.18, 0.40)))),
            b'k' => Some((
                coda_unvoiced_stop(ConsonantPlace::Velar, (1_680.0, 2_950.0), 0.16),
                sib_s,
            )),
            b'p' => Some((
                coda_unvoiced_stop(ConsonantPlace::Bilabial, (920.0, 1_680.0), 0.16),
                sib_s,
            )),
            _ => None,
        };
        if let Some((c1, c2)) = plural_pair {
            return Some((Some(c1), Some(c2)));
        }
    }
    None
}

#[must_use]
fn classify_tri_coda_cluster(
    stem: &str,
    clean: &str,
) -> Option<(Option<ConsonantArticulation>, ConsonantArticulation)> {
    let sb = stem.as_bytes();
    if stem.ends_with("ght") {
        return Some((None, coda_alveolar_t_stop()));
    }
    if stem.ends_with("ghts") {
        return Some((None, alveolar_affricate(false, 0.050, 0.18, 0.40)));
    }
    if stem.ends_with("ngs") {
        return Some((
            Some(nasal_articulation(ConsonantPlace::Velar, 0.048, 0.18)),
            alveolar_coda_sibilant(true),
        ));
    }
    if stem.ends_with("ths") {
        return Some((
            Some(dental_fricative(false, 0.042, 0.15, 0.18)),
            alveolar_cluster_sibilant(),
        ));
    }
    if sb.len() < 3 {
        return None;
    }
    let tri = &sb[sb.len() - 3..];
    let rhotic_pre = liquid_glide_articulation(ConsonantPlace::Retroflex, 0.044);
    let nasal_pre = nasal_articulation(ConsonantPlace::Alveolar, 0.048, 0.18);
    let lab_pre = nasal_articulation(ConsonantPlace::Bilabial, 0.050, 0.18);
    let dark_pre = liquid_glide_articulation(ConsonantPlace::LateralDark, 0.048);
    let aff_ts = alveolar_affricate(false, 0.048, 0.17, 0.40);
    let aff_dz = alveolar_affricate(true, 0.046, 0.17, 0.24);
    let sib_z = alveolar_coda_sibilant(true);
    match tri {
        b"rts" => Some((Some(rhotic_pre), aff_ts)),
        b"rds" => Some((Some(rhotic_pre), aff_dz)),
        b"nts" => Some((Some(nasal_pre), aff_ts)),
        b"nds" => Some((Some(nasal_pre), aff_dz)),
        b"lts" if !has_silent_l_coda(clean) => Some((Some(dark_pre), aff_ts)),
        b"lds" if !has_silent_l_coda(clean) => Some((Some(dark_pre), aff_dz)),
        b"lls" | b"rls" if !has_silent_l_coda(clean) => Some((Some(dark_pre), sib_z)),
        b"rms" => Some((Some(lab_pre), sib_z)),
        b"rns" => Some((Some(nasal_pre), sib_z)),
        b"mpt" => Some((Some(lab_pre), coda_alveolar_t_stop())),
        _ => None,
    }
}

#[must_use]
fn classify_two_stage_stem_cluster(
    stem: &str,
    clean: &str,
) -> Option<(Option<ConsonantArticulation>, ConsonantArticulation)> {
    let sb = stem.as_bytes();
    if sb.len() < 2 {
        return None;
    }
    if let Some(tri) = classify_tri_coda_cluster(stem, clean) {
        return Some(tri);
    }
    // Double-consonant spellings (`fall, call, miss, pass, kiss, off, tell, will`) -> single coda.
    let pair = [sb[sb.len() - 2], sb[sb.len() - 1]];
    if pair[0] == pair[1] {
        return classify_single_coda_letter(pair[1], clean).map(|c| (None, c));
    }
    if stem.ends_with("ck") {
        return Some((
            None,
            coda_unvoiced_stop(ConsonantPlace::Velar, (1_680.0, 2_950.0), 0.19),
        ));
    }
    if pair[1] == b'x' {
        return Some((
            Some(coda_unvoiced_stop(
                ConsonantPlace::Velar,
                (1_680.0, 2_950.0),
                0.16,
            )),
            alveolar_coda_sibilant(false),
        ));
    }

    let dark_l = liquid_glide_articulation(ConsonantPlace::LateralDark, 0.048);
    let rhotic = liquid_glide_articulation(ConsonantPlace::Retroflex, 0.044);
    let alv_n = nasal_articulation(ConsonantPlace::Alveolar, 0.048, 0.18);
    let lab_m = nasal_articulation(ConsonantPlace::Bilabial, 0.050, 0.18);
    let vel_ng = nasal_articulation(ConsonantPlace::Velar, 0.048, 0.18);
    let stop_p = coda_unvoiced_stop(ConsonantPlace::Bilabial, (920.0, 1_680.0), 0.18);
    let stop_t = coda_alveolar_t_stop();
    let stop_k = coda_unvoiced_stop(ConsonantPlace::Velar, (1_680.0, 2_950.0), 0.19);
    let stop_b = coda_voiced_stop(ConsonantPlace::Bilabial, (920.0, 1_580.0), 0.14);
    let stop_d = coda_voiced_stop(ConsonantPlace::Alveolar, (1_850.0, 2_900.0), 0.16);
    let stop_g = coda_voiced_stop(ConsonantPlace::Velar, (1_450.0, 2_450.0), 0.15);
    let fric_f = soft_labiodental_fricative(false, 0.042, 0.15, 0.15);
    let fric_v = soft_labiodental_fricative(true, 0.040, 0.14, 0.09);
    let sib_s = alveolar_cluster_sibilant();
    let sib_z = alveolar_coda_sibilant(true);

    // Dark-lateral `-lC` clusters (skipping silent-`l` words like `walk, calm, half, could, folk`).
    if pair[0] == b'l' && !has_silent_l_coda(clean) {
        let second = match pair[1] {
            b'd' => Some(stop_d),
            b't' => Some(stop_t),
            b'p' => Some(stop_p),
            b'k' => Some(stop_k),
            b'f' => Some(fric_f),
            b'v' => Some(fric_v),
            b'm' => Some(nasal_articulation(ConsonantPlace::Bilabial, 0.056, 0.22)),
            b's' => Some(sib_z),
            _ => None,
        };
        if let Some(c2) = second {
            return Some((Some(dark_l), c2));
        }
    }

    // Rhotic `-rC` clusters (`-rd, -rt, -rk, -rp, -rb, -rf, -rn, -rm, -rs -> /ɹz/, -rl`).
    if pair[0] == b'r' {
        let second = match pair[1] {
            b'd' => Some(stop_d),
            b't' => Some(stop_t),
            b'k' | b'c' => Some(stop_k),
            b'p' => Some(stop_p),
            b'b' => Some(stop_b),
            b'f' => Some(fric_f),
            b'v' => Some(fric_v),
            b'n' => Some(nasal_articulation(ConsonantPlace::Alveolar, 0.054, 0.20)),
            b'm' => Some(nasal_articulation(ConsonantPlace::Bilabial, 0.058, 0.22)),
            b's' => Some(sib_z),
            b'l' => Some(dark_l),
            _ => None,
        };
        if let Some(c2) = second {
            return Some((Some(rhotic), c2));
        }
    }

    // Nasal, voiced-plural, obstruent, and affricate two-stage coda clusters.
    match &pair {
        b"nd" => Some((Some(alv_n), stop_d)),
        b"nt" => Some((Some(alv_n), stop_t)),
        b"nk" => Some((Some(vel_ng), stop_k)),
        b"mp" => Some((Some(lab_m), stop_p)),
        b"ns" | b"nz" => Some((Some(alv_n), sib_z)),
        b"ms" | b"mz" => Some((Some(lab_m), sib_z)),
        b"bs" => Some((Some(stop_b), sib_z)),
        b"gs" => Some((Some(stop_g), sib_z)),
        b"vs" => Some((Some(fric_v), sib_z)),
        b"st" => Some((Some(sib_s), stop_t)),
        b"sp" => Some((Some(sib_s), stop_p)),
        b"sk" => Some((Some(sib_s), stop_k)),
        b"ft" => Some((Some(fric_f), stop_t)),
        b"fs" => Some((Some(fric_f), sib_s)),
        b"pt" => Some((Some(stop_p), stop_t)),
        b"ct" | b"kt" => Some((Some(stop_k), stop_t)),
        b"ts" => Some((None, alveolar_affricate(false, 0.050, 0.18, 0.40))),
        b"dz" | b"ds" => Some((None, alveolar_affricate(true, 0.048, 0.17, 0.24))),
        b"ks" | b"cs" => Some((Some(stop_k), sib_s)),
        b"ps" => Some((Some(stop_p), sib_s)),
        _ if pair[1] == b's' && is_voiced_plural_stem(clean) => Some((None, sib_z)),
        _ => None,
    }
}

/// Classifies optional `(pre_coda, coda)` pair after handling silent letters, suffixes, and plurals.
#[must_use]
pub(super) fn classify_coda_cluster(
    clean: &str,
) -> (Option<ConsonantArticulation>, Option<ConsonantArticulation>) {
    if clean.len() < 2 || is_open_vowel_word(clean) {
        return (None, None);
    }
    if let Some(silent_or_digraph) = classify_silent_or_digraph_coda(clean) {
        return silent_or_digraph;
    }
    if let Some(special) = classify_special_e_ending(clean) {
        return special;
    }
    let stem = effective_coda_stem(clean);
    let Some(&last) = stem.as_bytes().last() else {
        return (None, None);
    };
    if stem.ends_with("ng") {
        return (
            None,
            Some(nasal_articulation(ConsonantPlace::Velar, 0.060, 0.22)),
        );
    }
    if stem.ends_with("sh") {
        return (None, Some(postalveolar_sibilant_coda()));
    }
    if stem.ends_with("tch") || stem.ends_with("ch") {
        return (None, Some(unvoiced_palatal_affricate(0.048, 0.17, 0.30)));
    }
    if stem.ends_with("th") {
        let voiced = matches!(
            clean,
            "with" | "smooth" | "breathe" | "soothe" | "bathe" | "clothe" | "loathe"
        );
        return (
            None,
            Some(dental_fricative(
                voiced,
                0.046,
                0.17,
                if voiced { 0.09 } else { 0.18 },
            )),
        );
    }
    if let Some((pre, c2)) = classify_two_stage_stem_cluster(stem, clean) {
        return (pre, Some(c2));
    }
    (None, classify_single_coda_letter(last, clean))
}

/// Applies 3-zone vowel-conditioned burst resonance to velar `/kʰ, g/` onsets:
/// back rounded (`"Calling"` `/kɔː/` -> `1,340 Hz`), open central (`"car"` `/kɑː/` -> `1,540 Hz`),
/// and front (`"key"` `/kiː/` -> `2,460 Hz`).
#[inline]
pub(super) const fn condition_velar_onset_burst(
    onset: &mut Option<ConsonantArticulation>,
    nucleus: FiveFormantTarget,
) {
    if let Some(cons) = onset
        && matches!(cons.place, ConsonantPlace::Velar)
        && matches!(
            cons.manner,
            ConsonantManner::PlosiveUnvoiced | ConsonantManner::PlosiveVoiced
        )
    {
        let vf2 = nucleus.freqs_hz[1];
        let (f1, f2, bw) = if vf2 < VELAR_BACK_F2_SPLIT_HZ {
            VELAR_BACK_BURST
        } else if vf2 < VELAR_MID_F2_SPLIT_HZ {
            VELAR_MID_BURST
        } else {
            VELAR_FRONT_BURST
        };
        cons.primary_freq_hz = f1;
        cons.secondary_freq_hz = f2;
        cons.bandwidth_hz = if cons.voiced { bw + 80.0 } else { bw };
    }
}

/// Analyzes a raw English syllable into a complete zero-allocation [`FormantSyllablePlan`].
#[must_use]
pub fn analyze_formant_syllable(raw_syllable: &str) -> FormantSyllablePlan {
    let mut buf = [0u8; 32];
    let mut len = 0usize;
    for b in raw_syllable.bytes() {
        if b.is_ascii_alphabetic() && len < buf.len() {
            buf[len] = b.to_ascii_lowercase();
            len += 1;
        }
    }
    let clean = core::str::from_utf8(&buf[..len]).unwrap_or("la");
    if clean.is_empty() {
        return FormantSyllablePlan::pure_vowel(vowel_aa(0.0));
    }
    let mut onset = classify_onset_articulation(clean);
    let onset_glide = classify_onset_glide(clean);
    let (pre_coda, coda) = classify_coda_cluster(clean);
    let has_nasal_coda = pre_coda.is_some_and(|c| c.manner == ConsonantManner::Nasal)
        || coda.is_some_and(|c| c.manner == ConsonantManner::Nasal);
    let (nucleus, offglide, diphthong_start_frac) =
        classify_syllable_vowel_with_timing(clean, has_nasal_coda);
    condition_velar_onset_burst(&mut onset, nucleus);
    FormantSyllablePlan {
        onset,
        onset_glide,
        nucleus,
        offglide,
        diphthong_start_frac,
        pre_coda,
        coda,
        unreleased_stop: false,
        coda_tap_scale: 1.0,
        moraic_nasal_only: false,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::phonology::{
            ConsonantManner, ConsonantPlace, vowel_aa, vowel_ae, vowel_ah, vowel_ao, vowel_eh,
            vowel_er, vowel_ih, vowel_iy, vowel_ow_nucleus, vowel_schwa, vowel_uh, vowel_uw,
        },
        analyze_formant_syllable,
    };

    #[test]
    fn classifies_final_y_digraphs_silent_ye_onglides_and_lse_coda_clusters() {
        for w in ["hey", "lay", "pay", "day", "say", "way", "may", "bay"] {
            let p = analyze_formant_syllable(w);
            assert_eq!(p.nucleus.freqs_hz, vowel_eh(0.0).freqs_hz, "`{w}` nucleus");
            assert_eq!(
                p.offglide.map(|g| g.freqs_hz),
                Some(vowel_iy(0.0).freqs_hz),
                "`{w}` must select /eɪ/"
            );
            assert!(p.pre_coda.is_none() && p.coda.is_none(), "`{w}` open vowel");
        }
        for w in ["boy", "joy", "toy"] {
            let p = analyze_formant_syllable(w);
            assert_eq!(p.nucleus.freqs_hz, vowel_ao(0.0).freqs_hz, "`{w}` nucleus");
            assert_eq!(
                p.offglide.map(|g| g.freqs_hz),
                Some(vowel_ih(0.0).freqs_hz),
                "`{w}` must select /ɔɪ/"
            );
            assert!(p.pre_coda.is_none() && p.coda.is_none(), "`{w}` open vowel");
        }

        let key = analyze_formant_syllable("key");
        assert_eq!(key.nucleus.freqs_hz, vowel_iy(0.0).freqs_hz);
        assert!(key.offglide.is_none() && key.coda.is_none());

        for w in ["any", "many"] {
            let p = analyze_formant_syllable(w);
            assert_eq!(p.nucleus.freqs_hz, vowel_eh(0.0).freqs_hz, "`{w}` -> /ɛ/");
            assert!(p.offglide.is_none() && p.coda.is_none());
        }

        for w in [
            "my", "by", "fly", "cry", "try", "sky", "dry", "shy", "why", "guy", "buy", "bye",
            "rye", "dye",
        ] {
            let p = analyze_formant_syllable(w);
            assert_eq!(p.nucleus.freqs_hz, vowel_aa(0.0).freqs_hz, "`{w}` nucleus");
            assert_eq!(
                p.offglide.map(|g| g.freqs_hz),
                Some(vowel_ih(0.0).freqs_hz),
                "`{w}` must select /aɪ/"
            );
            assert!(p.pre_coda.is_none() && p.coda.is_none(), "`{w}` open vowel");
        }

        for w in ["bye", "rye", "dye", "lye", "eye", "buy", "guy", "my", "by"] {
            assert_eq!(
                analyze_formant_syllable(w).onset_glide,
                None,
                "`{w}` must not emit a spurious palatal /j/ onglide"
            );
        }
        for w in [
            "kyo", "ryu", "byu", "myu", "hyu", "pyu", "gyo", "nya", "fya",
        ] {
            assert_eq!(
                analyze_formant_syllable(w).onset_glide,
                Some(ConsonantPlace::Palatal),
                "`{w}` must preserve palatal /j/ onglide"
            );
        }

        for (w, expected_vowel) in [
            ("pulse", vowel_ah(0.0)),
            ("false", vowel_ao(0.0)),
            ("else", vowel_eh(0.0)),
        ] {
            let p = analyze_formant_syllable(w);
            assert_eq!(p.nucleus.freqs_hz, expected_vowel.freqs_hz, "`{w}` vowel");
            assert_eq!(
                p.pre_coda.map(|c| (c.manner, c.place, c.voiced)),
                Some((
                    ConsonantManner::LiquidGlide,
                    ConsonantPlace::LateralDark,
                    true
                )),
                "`{w}` must have dark lateral /ɫ/ pre-coda"
            );
            assert_eq!(
                p.coda.map(|c| (c.manner, c.place, c.voiced)),
                Some((
                    ConsonantManner::SibilantAlveolar,
                    ConsonantPlace::Alveolar,
                    false
                )),
                "`{w}` must have unvoiced alveolar /s/ coda"
            );
        }
    }

    #[test]
    fn classifies_v6_english_g2p_suffixes_silent_letters_ear_ow_and_voiced_plurals() {
        // Silent `h`, `wh->/h/`, `kn/gn/wr`, `-stle/-sten`, `-mb/-mn/-lk`, soft `g`, `gh->/f/`.
        for w in ["hour", "honest", "honor", "heir", "herb"] {
            assert!(
                analyze_formant_syllable(w).onset.is_none(),
                "`{w}` silent h"
            );
        }
        for w in ["who", "whose", "whom", "whole"] {
            let on = analyze_formant_syllable(w).onset.expect("h onset");
            assert_eq!(on.manner, ConsonantManner::AspirateGlottal, "`{w}` wh->/h/");
        }
        assert_eq!(
            analyze_formant_syllable("know").onset.map(|c| c.manner),
            Some(ConsonantManner::Nasal)
        );
        assert_eq!(
            analyze_formant_syllable("write").onset.map(|c| c.place),
            Some(ConsonantPlace::Retroflex)
        );
        assert_eq!(
            analyze_formant_syllable("gem").onset.map(|c| c.manner),
            Some(ConsonantManner::Affricate)
        );
        for w in ["rough", "tough", "enough", "laugh", "cough"] {
            let c = analyze_formant_syllable(w).coda.expect("gh->/f/ coda");
            assert_eq!(
                (c.manner, c.place),
                (ConsonantManner::FricativeSoft, ConsonantPlace::Labiodental)
            );
        }
        assert_eq!(
            analyze_formant_syllable("castle").coda.map(|c| c.place),
            Some(ConsonantPlace::LateralDark)
        );
        assert_eq!(
            analyze_formant_syllable("listen")
                .pre_coda
                .map(|c| c.manner),
            Some(ConsonantManner::SibilantAlveolar)
        );
        assert_eq!(
            analyze_formant_syllable("hymn").coda.map(|c| c.place),
            Some(ConsonantPlace::Bilabial)
        );
        assert!(analyze_formant_syllable("folk").pre_coda.is_none());

        // `-tion/-sion/-ture/-ous`, `qu/gu` vowel skip, short `oo`/`ea`, `ow`, 4-way `ear`.
        let tion = analyze_formant_syllable("tion");
        assert_eq!(
            tion.onset.map(|c| (c.manner, c.voiced)),
            Some((ConsonantManner::SibilantPostalveolar, false))
        );
        assert_eq!(tion.nucleus.freqs_hz, vowel_schwa(0.0).freqs_hz);
        assert_eq!(
            analyze_formant_syllable("sion")
                .onset
                .map(|c| (c.manner, c.voiced)),
            Some((ConsonantManner::SibilantPostalveolar, true))
        );
        assert_eq!(
            analyze_formant_syllable("ture").onset.map(|c| c.manner),
            Some(ConsonantManner::Affricate)
        );
        assert_eq!(
            analyze_formant_syllable("famous").nucleus.freqs_hz,
            vowel_schwa(0.0).freqs_hz
        );
        assert_eq!(
            analyze_formant_syllable("quick").nucleus.freqs_hz,
            vowel_ih(0.0).freqs_hz
        );
        assert_eq!(
            analyze_formant_syllable("guess").nucleus.freqs_hz,
            vowel_eh(0.0).freqs_hz
        );
        assert_eq!(
            analyze_formant_syllable("book").nucleus.freqs_hz,
            vowel_uh(0.0).freqs_hz
        );
        assert_eq!(
            analyze_formant_syllable("moon").nucleus.freqs_hz,
            vowel_uw(0.0).freqs_hz
        );
        assert_eq!(
            analyze_formant_syllable("bread").nucleus.freqs_hz,
            vowel_eh(0.0).freqs_hz
        );
        assert_eq!(
            analyze_formant_syllable("laugh").nucleus.freqs_hz,
            vowel_ae(0.0).freqs_hz
        );
        assert_eq!(
            analyze_formant_syllable("shadow").nucleus.freqs_hz,
            vowel_ow_nucleus(0.0).freqs_hz
        );
        assert_eq!(
            analyze_formant_syllable("crown")
                .offglide
                .map(|g| g.freqs_hz),
            Some(vowel_uw(0.0).freqs_hz)
        );
        // 4-way `ear`: hear (/ɪɹ/), bear (/ɛɹ/), earth (/ɝ/), heart (/ɑː/).
        assert_eq!(
            analyze_formant_syllable("hear").nucleus.freqs_hz,
            vowel_ih(0.0).freqs_hz
        );
        assert_eq!(
            analyze_formant_syllable("bear").nucleus.freqs_hz,
            vowel_eh(0.0).freqs_hz
        );
        assert_eq!(
            analyze_formant_syllable("earth").nucleus.freqs_hz,
            vowel_er(0.0).freqs_hz
        );
        assert_eq!(
            analyze_formant_syllable("heart").nucleus.freqs_hz,
            vowel_aa(0.0).freqs_hz
        );

        // Voiced plural `-z` clusters (`dreams, stars, songs, calls, days`) vs unvoiced `walks`.
        for w in ["dreams", "stars", "songs", "calls", "days", "runs"] {
            assert_eq!(
                analyze_formant_syllable(w).coda.map(|c| c.voiced),
                Some(true),
                "`{w}` plural coda must be voiced /z/"
            );
        }
        assert_eq!(
            analyze_formant_syllable("walks").coda.map(|c| c.voiced),
            Some(false)
        );

        // 3-zone velar `/k/` + split `Labiodental` `/f/` vs `Dental` `/θ/`.
        let call_k = analyze_formant_syllable("call")
            .onset
            .expect("k")
            .primary_freq_hz;
        let car_k = analyze_formant_syllable("car")
            .onset
            .expect("k")
            .primary_freq_hz;
        let key_k = analyze_formant_syllable("key")
            .onset
            .expect("k")
            .primary_freq_hz;
        assert!(call_k < 1_400.0 && (1_500.0..1_600.0).contains(&car_k) && key_k > 2_400.0);
        assert_eq!(
            analyze_formant_syllable("feel").onset.map(|c| c.place),
            Some(ConsonantPlace::Labiodental)
        );
        assert_eq!(
            analyze_formant_syllable("through").onset.map(|c| c.place),
            Some(ConsonantPlace::Dental)
        );
        // Short `-xes`/`buses` never false-match silent-`e`; monosyllabic `-ied` sings `/aɪ/`.
        assert!(analyze_formant_syllable("boxes").offglide.is_none());
        assert!(analyze_formant_syllable("fixes").offglide.is_none());
        assert!(analyze_formant_syllable("buses").nucleus.freqs_hz[0] > 520.0);
        for w in ["cried", "died", "tried"] {
            assert!(
                analyze_formant_syllable(w).offglide.is_some(),
                "`{w}` must sing /aɪ/ diphthong"
            );
        }
    }
}
