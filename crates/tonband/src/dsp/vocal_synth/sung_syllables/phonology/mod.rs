//! English singing phonology (`formant_v6`): 5-formant monophthong, diphthong & rhotic targets,
//! 3-zone vowel-conditioned velar loci, split labiodental/dental places, and consonant models.

mod g2p;

pub(super) use g2p::{
    classify_onset_articulation, classify_single_coda_letter, classify_syllable_vowel_with_timing,
    effective_coda_stem, has_silent_b_coda, has_silent_l_coda, has_silent_n_after_m,
    is_voiced_plural_stem,
};

pub(super) use super::{
    phonology_align::{align_speech_to_syllables, syllable_spoken_duration_weight},
    phonology_clusters::{FormantSyllablePlan, analyze_formant_syllable},
};

/// Number of oral vocal-tract formants (`F1..F5`) modeled by the singing synthesizer.
pub const NUM_TRACT_FORMANTS: usize = 5;

/// Default diphthong glide onset fraction inside the syllable's vowel span (`/aɪ, eɪ, ɔɪ, aʊ/`).
pub(super) const DEFAULT_DIPHTHONG_START_FRAC: f32 = 0.36;
/// Later, gentler rounding onset fraction for English `/oʊ/` (`so, go, hold, home, glow`).
pub(super) const OW_DIPHTHONG_START_FRAC: f32 = 0.52;

/// 3-zone vowel-conditioned velar `/kʰ, g/` burst & locus boundaries (`F2` in Hz).
pub(super) const VELAR_BACK_F2_SPLIT_HZ: f32 = 1_060.0;
pub(super) const VELAR_MID_F2_SPLIT_HZ: f32 = 1_520.0;
pub(super) const VELAR_BACK_BURST: (f32, f32, f32) = (1_340.0, 2_220.0, 580.0);
pub(super) const VELAR_MID_BURST: (f32, f32, f32) = (1_540.0, 2_480.0, 620.0);
pub(super) const VELAR_FRONT_BURST: (f32, f32, f32) = (2_460.0, 3_340.0, 680.0);

/// Default upper formants `F4` (singer's formant cluster) and `F5` in Hz for neutral tract (`1.0`).
pub(super) const DEFAULT_F4_HZ: f32 = 3_280.0;
pub(super) const DEFAULT_F5_HZ: f32 = 3_960.0;

/// Flesh-walled modal singing bandwidths `B1..B5` in Hz eliminating hollow pipe resonance.
const DEFAULT_BW: [f32; NUM_TRACT_FORMANTS] = [72.0, 114.0, 190.0, 270.0, 350.0];

/// Parallel-branch relative presence weights `(A1..A5)` calibrated with tracheal anti-boxiness
/// for open, phase-coherent human singing formants matching human singer LTAS.
pub(super) const FRONT_HIGH_PARALLEL: [f32; NUM_TRACT_FORMANTS] = [0.36, 0.58, 0.44, 0.26, 0.13];
pub(super) const FRONT_MID_PARALLEL: [f32; NUM_TRACT_FORMANTS] = [0.39, 0.54, 0.38, 0.23, 0.11];
pub(super) const OPEN_CENTRAL_PARALLEL: [f32; NUM_TRACT_FORMANTS] = [0.40, 0.60, 0.38, 0.24, 0.12];
pub(super) const BACK_ROUNDED_PARALLEL: [f32; NUM_TRACT_FORMANTS] = [0.44, 0.52, 0.19, 0.14, 0.07];
/// Rhotic American `/ɝ, ɚ/` parallel weights emphasizing the lowered `1,640 Hz` `F3` resonance.
pub(super) const RHOTIC_PARALLEL: [f32; NUM_TRACT_FORMANTS] = [0.38, 0.54, 0.48, 0.22, 0.10];

/// Complete 5-formant vocal-tract posture for a vowel nucleus or diphthong offglide.
#[derive(Debug, Clone, Copy)]
pub struct FiveFormantTarget {
    /// Oral formant center frequencies `F1..F5` in Hz (neutral reference tract `scale = 1.0`).
    pub freqs_hz: [f32; NUM_TRACT_FORMANTS],
    /// Oral formant `-3 dB` bandwidths `B1..B5` in Hz.
    pub bws_hz: [f32; NUM_TRACT_FORMANTS],
    /// Parallel-branch formant amplitude gains `A1..A5`.
    pub parallel_gains: [f32; NUM_TRACT_FORMANTS],
    /// Coarticulatory nasalization on the vowel body (`0.0..0.35`).
    pub nasal_coupling: f32,
}

impl FiveFormantTarget {
    #[must_use]
    pub const fn new(
        freqs_hz: [f32; NUM_TRACT_FORMANTS],
        bws_hz: [f32; NUM_TRACT_FORMANTS],
        parallel_gains: [f32; NUM_TRACT_FORMANTS],
        nasal_coupling: f32,
    ) -> Self {
        Self {
            freqs_hz,
            bws_hz,
            parallel_gains,
            nasal_coupling,
        }
    }

    #[inline]
    #[must_use]
    pub const fn lerp(self, other: Self, t: f32) -> Self {
        let u = t.clamp(0.0, 1.0);
        let inv = 1.0 - u;
        let mut freqs_hz = [0.0; NUM_TRACT_FORMANTS];
        let mut bws_hz = [0.0; NUM_TRACT_FORMANTS];
        let mut parallel_gains = [0.0; NUM_TRACT_FORMANTS];
        let mut i = 0;
        while i < NUM_TRACT_FORMANTS {
            freqs_hz[i] = self.freqs_hz[i] * inv + other.freqs_hz[i] * u;
            bws_hz[i] = self.bws_hz[i] * inv + other.bws_hz[i] * u;
            parallel_gains[i] = self.parallel_gains[i] * inv + other.parallel_gains[i] * u;
            i += 1;
        }
        Self {
            freqs_hz,
            bws_hz,
            parallel_gains,
            nasal_coupling: self.nasal_coupling * inv + other.nasal_coupling * u,
        }
    }
}

/// Articulatory manner class determining consonant excitation synthesis and envelope contour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsonantManner {
    /// Alveolar sibilant (`/s/`, `/z/`): crisp high-band `6.35–8.6 kHz` frication.
    SibilantAlveolar,
    /// Postalveolar sibilant (`/ʃ/`, `/ʒ/` as in `"shine"`): warm `2.68–3.92 kHz` frication.
    SibilantPostalveolar,
    /// Alveolar or postalveolar affricate (`/ts/`, `/dz/`, `/tʃ/`, `/dʒ/`).
    Affricate,
    /// Sibilant + stop onset cluster (`/sk/`, `/st/`, `/sp/` as in `"sky"`, `"star"`).
    SibilantStopCluster,
    /// Soft diffuse non-sibilant fricative (`/f/`, `/v/`, `/θ/`, `/ð/`, Japanese `/ɸ/`).
    FricativeSoft,
    /// Pure `KLGLOTT88` `AH` glottal aspirate (`/h/` + `[ɦ]` as in `"hold"`, `"hearts"`, `"home"`).
    AspirateGlottal,
    /// Unvoiced aspirated plosive (`/pʰ/`, `/tʰ/`, `/kʰ/`): closure + burst + vowel-cavity VOT.
    PlosiveUnvoiced,
    /// Voiced plosive (`/b/`, `/d/`, `/g/`): oral occlusion with voice bar + locus release.
    PlosiveVoiced,
    /// Voiced nasal resonant (`/m/`, `/n/`, `/ŋ/` as in `"home"`, `"shine"`, `"night"`).
    Nasal,
    /// Voiced lateral liquid, tap, or semivowel glide (`/l/`, `/ɫ/`, `/ɹ/`, `/ɾ/`, `/w/`, `/j/`).
    LiquidGlide,
}

/// Articulatory place of constriction providing `F1/F2/F3` coarticulatory locus targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsonantPlace {
    /// Lips (`/p, b, m, ɸ/`): low downward `F2` locus (`~760 Hz`).
    Bilabial,
    /// Rounded labiovelar glide (`/w/`): deeply lowered `F1/F2` (`[295, 680, 2220] Hz`).
    LabialW,
    /// Lower-lip to upper-teeth (`/f, v/`): low `~1,040 Hz` `F2` locus creating upward CV sweep.
    Labiodental,
    /// Tongue-tip to upper-teeth (`/θ, ð/`): mid-front `~1,480 Hz` `F2` dental locus.
    Dental,
    /// Alveolar ridge (`/t, d, n, s, z, ɾ/`): `~1,760 Hz` `F2` locus.
    Alveolar,
    /// Syllable-onset clear alveolar lateral (`/l/` as in `"light"`, `"lost"`).
    LateralClear,
    /// Syllable-coda velarized dark lateral (`/ɫ/` as in `"feel"`, `"call"`, `"hold"`, `"gold"`).
    LateralDark,
    /// Postalveolar / palatal (`/ʃ, ʒ, tʃ, dʒ, j/`): raised `F2` (`~2,080 Hz`).
    Palatal,
    /// Soft palate (`/k, g, ŋ/`): 3-zone back/central/front vowel-conditioned velar pinch.
    Velar,
    /// Retroflex / bunched American `/ɹ/`: deeply lowered `F3` (`~1,620 Hz`).
    Retroflex,
    /// Open glottis (`/h/`): adopts adjacent vowel tract posture with zero oral constriction.
    Glottal,
}

impl ConsonantPlace {
    /// Returns the `[F1, F2, F3]` coarticulatory locus in Hz conditioned on adjacent vowel `v`.
    #[must_use]
    pub const fn locus_f123(self, v: FiveFormantTarget) -> [f32; 3] {
        let vf2 = v.freqs_hz[1];
        match self {
            Self::Bilabial => [275.0, 760.0 + 0.14 * (vf2 - 1_000.0), 2_250.0],
            Self::LabialW => [295.0, 680.0, 2_220.0],
            Self::Labiodental => [300.0, 1_040.0 + 0.14 * (vf2 - 1_100.0), 2_340.0],
            Self::Dental => [315.0, 1_480.0 + 0.14 * (vf2 - 1_450.0), 2_540.0],
            Self::Alveolar => [305.0, 1_760.0 + 0.15 * (vf2 - 1_760.0), 2_560.0],
            Self::LateralClear => [320.0, 1_020.0 + 0.12 * (vf2 - 1_200.0), 2_740.0],
            Self::LateralDark => [435.0, 780.0 + 0.08 * (vf2 - 1_000.0), 2_580.0],
            Self::Palatal => [285.0, 2_080.0 + 0.12 * (vf2 - 2_080.0), 2_720.0],
            Self::Velar => {
                if vf2 < VELAR_BACK_F2_SPLIT_HZ {
                    [290.0, 1_120.0, 2_060.0]
                } else if vf2 < VELAR_MID_F2_SPLIT_HZ {
                    [295.0, 1_340.0, 2_160.0]
                } else {
                    [290.0, 1_960.0, 2_380.0]
                }
            }
            Self::Retroflex => [380.0, 1_250.0 + 0.16 * (vf2 - 1_250.0), 1_620.0],
            Self::Glottal => [v.freqs_hz[0], v.freqs_hz[1], v.freqs_hz[2]],
        }
    }

    /// Characteristic low nasal-murmur fundamental pole (Hz) for `/m/`, `/n/`, `/ŋ/`.
    #[must_use]
    pub const fn nasal_pole_hz(self) -> f32 {
        match self {
            Self::Bilabial => 262.0,
            Self::Velar => 298.0,
            _ => 280.0,
        }
    }

    /// Place-differentiated upper nasal resonance pole (Hz) distinguishing `-m` from `-n`/`-ŋ`.
    #[must_use]
    pub const fn nasal_upper_pole_hz(self) -> f32 {
        match self {
            Self::Bilabial => 1_080.0,
            Self::Velar => 2_120.0,
            _ => 1_720.0,
        }
    }

    /// Maximum vowel-to-coda (`VC`) formant-locus blend weight for this articulatory place.
    #[must_use]
    pub const fn vc_locus_blend(self) -> f32 {
        match self {
            Self::LateralDark => 0.80,
            Self::Bilabial => 0.76,
            Self::Retroflex => 0.68,
            _ => 0.56,
        }
    }
}

/// Complete phonetic specification of an onset or coda consonant.
#[derive(Debug, Clone, Copy)]
pub struct ConsonantArticulation {
    pub manner: ConsonantManner,
    pub place: ConsonantPlace,
    /// Whether vocal-fold phonation runs continuously through the consonant.
    pub voiced: bool,
    /// Nominal acoustic duration in seconds for natural-tempo singing.
    pub nominal_sec: f32,
    /// Maximum fraction of a note's total duration this consonant may occupy.
    pub max_note_frac: f32,
    /// Primary band-shaping center frequency in Hz (neutral tract).
    pub primary_freq_hz: f32,
    /// Secondary band-shaping center frequency in Hz (for broad sibilants/fricatives).
    pub secondary_freq_hz: f32,
    /// Primary resonator bandwidth in Hz.
    pub bandwidth_hz: f32,
    /// Calibrated linear noise/burst gain separating crisp `/s/` from diffuse `/f, θ/`.
    pub level: f32,
}

/// Complete phonetic decomposition of a sung syllable (shared with `neural_models::nsf_singer`).
#[cfg(any(feature = "std", test))]
#[derive(Debug, Clone, Copy)]
pub struct SyllablePhonology {
    pub onset: Option<ConsonantArticulation>,
    pub nucleus: FiveFormantTarget,
    pub offglide: Option<FiveFormantTarget>,
    pub coda: Option<ConsonantArticulation>,
}

// ── Cardinal & English vowel constructors ───────────────────────────────────

#[must_use]
pub const fn vowel_iy(nasal: f32) -> FiveFormantTarget {
    FiveFormantTarget::new(
        [285.0, 2_250.0, 2_950.0, 3_440.0, 4_120.0],
        [62.0, 112.0, 185.0, 270.0, 350.0],
        FRONT_HIGH_PARALLEL,
        nasal,
    )
}

#[must_use]
pub const fn vowel_ih(nasal: f32) -> FiveFormantTarget {
    FiveFormantTarget::new(
        [395.0, 1_940.0, 2_560.0, 3_380.0, 4_040.0],
        [68.0, 115.0, 188.0, 270.0, 350.0],
        FRONT_HIGH_PARALLEL,
        nasal,
    )
}

#[must_use]
pub const fn vowel_eh(nasal: f32) -> FiveFormantTarget {
    FiveFormantTarget::new(
        [525.0, 1_810.0, 2_480.0, 3_350.0, 4_010.0],
        [74.0, 118.0, 192.0, 270.0, 350.0],
        FRONT_MID_PARALLEL,
        nasal,
    )
}

#[must_use]
pub const fn vowel_ae(nasal: f32) -> FiveFormantTarget {
    FiveFormantTarget::new(
        [655.0, 1_660.0, 2_430.0, 3_340.0, 3_990.0],
        [80.0, 124.0, 195.0, 275.0, 355.0],
        FRONT_MID_PARALLEL,
        nasal,
    )
}

#[must_use]
pub const fn vowel_aa(nasal: f32) -> FiveFormantTarget {
    FiveFormantTarget::new(
        [715.0, 1_130.0, 2_450.0, 3_290.0, 3_960.0],
        [82.0, 116.0, 192.0, 270.0, 350.0],
        OPEN_CENTRAL_PARALLEL,
        nasal,
    )
}

#[must_use]
pub const fn vowel_ah(nasal: f32) -> FiveFormantTarget {
    FiveFormantTarget::new(
        [585.0, 1_210.0, 2_420.0, DEFAULT_F4_HZ, DEFAULT_F5_HZ],
        DEFAULT_BW,
        OPEN_CENTRAL_PARALLEL,
        nasal,
    )
}

#[must_use]
pub const fn vowel_schwa(nasal: f32) -> FiveFormantTarget {
    FiveFormantTarget::new(
        [495.0, 1_350.0, 2_420.0, DEFAULT_F4_HZ, DEFAULT_F5_HZ],
        [72.0, 116.0, 190.0, 270.0, 350.0],
        OPEN_CENTRAL_PARALLEL,
        nasal,
    )
}

#[must_use]
pub const fn vowel_ao(nasal: f32) -> FiveFormantTarget {
    FiveFormantTarget::new(
        [545.0, 880.0, 2_400.0, 3_260.0, 3_930.0],
        [76.0, 106.0, 188.0, 270.0, 350.0],
        BACK_ROUNDED_PARALLEL,
        nasal,
    )
}

#[must_use]
pub const fn vowel_ow_nucleus(nasal: f32) -> FiveFormantTarget {
    FiveFormantTarget::new(
        [475.0, 910.0, 2_370.0, 3_250.0, 3_920.0],
        [72.0, 104.0, 186.0, 270.0, 350.0],
        BACK_ROUNDED_PARALLEL,
        nasal,
    )
}

#[must_use]
pub const fn vowel_uh(nasal: f32) -> FiveFormantTarget {
    FiveFormantTarget::new(
        [425.0, 1_010.0, 2_280.0, 3_250.0, 3_920.0],
        [70.0, 108.0, 186.0, 270.0, 350.0],
        BACK_ROUNDED_PARALLEL,
        nasal,
    )
}

#[must_use]
pub const fn vowel_uw(nasal: f32) -> FiveFormantTarget {
    FiveFormantTarget::new(
        [310.0, 830.0, 2_250.0, 3_230.0, 3_890.0],
        [64.0, 100.0, 184.0, 270.0, 350.0],
        BACK_ROUNDED_PARALLEL,
        nasal,
    )
}

#[must_use]
pub const fn vowel_er(nasal: f32) -> FiveFormantTarget {
    FiveFormantTarget::new(
        [475.0, 1_330.0, 1_640.0, 3_270.0, 3_940.0],
        [74.0, 114.0, 168.0, 270.0, 350.0],
        RHOTIC_PARALLEL,
        nasal,
    )
}

/// Resolves an explicit `#aah`/`#ooh`/`#eh`/`#ee`/`#oh` vowel tag to a 5-formant posture.
#[must_use]
pub fn resolve_named_five_formants(vowel_tag: &str) -> FiveFormantTarget {
    match vowel_tag
        .trim()
        .trim_start_matches('#')
        .to_ascii_lowercase()
        .as_str()
    {
        "ooh" | "oo" | "u" | "uw" => vowel_uw(0.0),
        "eh" | "e" => vowel_eh(0.0),
        "ee" | "i" | "iy" => vowel_iy(0.0),
        "oh" | "o" | "oa" => vowel_ow_nucleus(0.0),
        _ => vowel_aa(0.0),
    }
}

#[inline]
#[must_use]
pub(super) const fn is_ascii_vowel(b: u8) -> bool {
    matches!(b, b'a' | b'e' | b'i' | b'o' | b'u')
}

#[inline]
#[must_use]
pub(super) const fn is_ascii_consonant(b: u8) -> bool {
    b.is_ascii_lowercase() && !is_ascii_vowel(b) && b != b'y'
}

// ── Shared consonant articulation constructors ──────────────────────────────

#[must_use]
pub(super) const fn sibilant_cluster_onset(
    place: ConsonantPlace,
    dur: f32,
    level: f32,
) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::SibilantStopCluster,
        place,
        voiced: false,
        nominal_sec: dur,
        max_note_frac: 0.22,
        primary_freq_hz: 6_350.0,
        secondary_freq_hz: 8_600.0,
        bandwidth_hz: 1_450.0,
        level,
    }
}

#[must_use]
pub(super) const fn postalveolar_sibilant_onset(voiced: bool) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::SibilantPostalveolar,
        place: ConsonantPlace::Palatal,
        voiced,
        nominal_sec: if voiced { 0.048 } else { 0.062 },
        max_note_frac: if voiced { 0.19 } else { 0.24 },
        primary_freq_hz: 2_680.0,
        secondary_freq_hz: 3_920.0,
        bandwidth_hz: 960.0,
        level: if voiced { 0.20 } else { 0.40 },
    }
}

#[must_use]
pub(super) const fn postalveolar_sibilant_coda() -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::SibilantPostalveolar,
        place: ConsonantPlace::Palatal,
        voiced: false,
        nominal_sec: 0.048,
        max_note_frac: 0.17,
        primary_freq_hz: 2_650.0,
        secondary_freq_hz: 3_880.0,
        bandwidth_hz: 960.0,
        level: 0.30,
    }
}

#[must_use]
pub(super) const fn alveolar_sibilant_onset(voiced: bool) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::SibilantAlveolar,
        place: ConsonantPlace::Alveolar,
        voiced,
        nominal_sec: if voiced { 0.048 } else { 0.064 },
        max_note_frac: if voiced { 0.19 } else { 0.25 },
        primary_freq_hz: 6_350.0,
        secondary_freq_hz: 8_600.0,
        bandwidth_hz: 1_450.0,
        level: if voiced { 0.22 } else { 0.48 },
    }
}

#[must_use]
pub(super) const fn alveolar_coda_sibilant(voiced: bool) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::SibilantAlveolar,
        place: ConsonantPlace::Alveolar,
        voiced,
        nominal_sec: 0.046,
        max_note_frac: 0.16,
        primary_freq_hz: 6_350.0,
        secondary_freq_hz: 8_600.0,
        bandwidth_hz: 1_450.0,
        level: if voiced { 0.20 } else { 0.34 },
    }
}

#[must_use]
pub(super) const fn unvoiced_palatal_affricate(
    nominal_sec: f32,
    max_note_frac: f32,
    level: f32,
) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::Affricate,
        place: ConsonantPlace::Palatal,
        voiced: false,
        nominal_sec,
        max_note_frac,
        primary_freq_hz: 2_850.0,
        secondary_freq_hz: 4_250.0,
        bandwidth_hz: 980.0,
        level,
    }
}

#[must_use]
pub(super) const fn voiced_palatal_affricate(
    nominal_sec: f32,
    max_note_frac: f32,
    level: f32,
) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::Affricate,
        place: ConsonantPlace::Palatal,
        voiced: true,
        nominal_sec,
        max_note_frac,
        primary_freq_hz: 2_800.0,
        secondary_freq_hz: 4_200.0,
        bandwidth_hz: 980.0,
        level,
    }
}

#[must_use]
pub(super) const fn alveolar_affricate(
    voiced: bool,
    nominal_sec: f32,
    max_note_frac: f32,
    level: f32,
) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::Affricate,
        place: ConsonantPlace::Alveolar,
        voiced,
        nominal_sec,
        max_note_frac,
        primary_freq_hz: 6_100.0,
        secondary_freq_hz: 8_350.0,
        bandwidth_hz: 1_400.0,
        level,
    }
}

#[must_use]
pub(super) const fn soft_labiodental_fricative(
    voiced: bool,
    nominal_sec: f32,
    max_note_frac: f32,
    level: f32,
) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::FricativeSoft,
        place: ConsonantPlace::Labiodental,
        voiced,
        nominal_sec,
        max_note_frac,
        primary_freq_hz: 1_550.0,
        secondary_freq_hz: 7_400.0,
        bandwidth_hz: 1_950.0,
        level,
    }
}

#[must_use]
pub(super) const fn dental_fricative(
    voiced: bool,
    nominal_sec: f32,
    max_note_frac: f32,
    level: f32,
) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::FricativeSoft,
        place: ConsonantPlace::Dental,
        voiced,
        nominal_sec,
        max_note_frac,
        primary_freq_hz: 2_150.0,
        secondary_freq_hz: 7_900.0,
        bandwidth_hz: 2_250.0,
        level,
    }
}

#[must_use]
pub(super) const fn glottal_aspirate_onset(nominal_sec: f32) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::AspirateGlottal,
        place: ConsonantPlace::Glottal,
        voiced: false,
        nominal_sec,
        max_note_frac: 0.24,
        primary_freq_hz: 1_500.0,
        secondary_freq_hz: 3_000.0,
        bandwidth_hz: 1_200.0,
        level: 0.20,
    }
}

#[must_use]
pub(super) const fn unvoiced_plosive(
    place: ConsonantPlace,
    nominal_sec: f32,
    (f1_hz, f2_hz, bw_hz): (f32, f32, f32),
    level: f32,
) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::PlosiveUnvoiced,
        place,
        voiced: false,
        nominal_sec,
        max_note_frac: 0.24,
        primary_freq_hz: f1_hz,
        secondary_freq_hz: f2_hz,
        bandwidth_hz: bw_hz,
        level,
    }
}

#[must_use]
pub(super) const fn coda_alveolar_t_stop() -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::PlosiveUnvoiced,
        place: ConsonantPlace::Alveolar,
        voiced: false,
        nominal_sec: 0.048,
        max_note_frac: 0.18,
        primary_freq_hz: 3_950.0,
        secondary_freq_hz: 6_050.0,
        bandwidth_hz: 1_300.0,
        level: 0.17,
    }
}

#[must_use]
pub(super) const fn coda_unvoiced_stop(
    place: ConsonantPlace,
    (f1_hz, f2_hz): (f32, f32),
    level: f32,
) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::PlosiveUnvoiced,
        place,
        voiced: false,
        nominal_sec: 0.048,
        max_note_frac: 0.18,
        primary_freq_hz: f1_hz,
        secondary_freq_hz: f2_hz,
        bandwidth_hz: 1_050.0,
        level,
    }
}

#[must_use]
pub(super) const fn coda_voiced_stop(
    place: ConsonantPlace,
    (f1_hz, f2_hz): (f32, f32),
    level: f32,
) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::PlosiveVoiced,
        place,
        voiced: true,
        nominal_sec: 0.044,
        max_note_frac: 0.17,
        primary_freq_hz: f1_hz,
        secondary_freq_hz: f2_hz,
        bandwidth_hz: 920.0,
        level,
    }
}

#[must_use]
pub(super) const fn voiced_plosive(
    place: ConsonantPlace,
    f1_hz: f32,
    level: f32,
) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::PlosiveVoiced,
        place,
        voiced: true,
        nominal_sec: 0.038,
        max_note_frac: 0.17,
        primary_freq_hz: f1_hz,
        secondary_freq_hz: f1_hz * 1.42,
        bandwidth_hz: 920.0,
        level,
    }
}

#[must_use]
pub(super) const fn nasal_articulation(
    place: ConsonantPlace,
    nominal_sec: f32,
    max_note_frac: f32,
) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::Nasal,
        place,
        voiced: true,
        nominal_sec,
        max_note_frac,
        primary_freq_hz: place.nasal_pole_hz(),
        secondary_freq_hz: place.nasal_upper_pole_hz(),
        bandwidth_hz: 78.0,
        level: 0.0,
    }
}

#[must_use]
pub(super) const fn liquid_glide_articulation(
    place: ConsonantPlace,
    nominal_sec: f32,
) -> ConsonantArticulation {
    ConsonantArticulation {
        manner: ConsonantManner::LiquidGlide,
        place,
        voiced: true,
        nominal_sec,
        max_note_frac: if matches!(place, ConsonantPlace::LateralDark) {
            0.20
        } else {
            0.16
        },
        primary_freq_hz: 1_200.0,
        secondary_freq_hz: 2_400.0,
        bandwidth_hz: 220.0,
        level: 0.0,
    }
}

/// Analyzes a raw syllable string into onset, vowel nucleus, diphthong offglide, and coda.
#[cfg(any(feature = "std", test))]
#[must_use]
pub fn analyze_syllable_phonology(raw_syllable: &str) -> SyllablePhonology {
    analyze_formant_syllable(raw_syllable).as_base_phonology()
}
