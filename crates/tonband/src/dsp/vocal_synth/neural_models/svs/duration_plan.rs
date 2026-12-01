//! Score-grid duration snapping, pre-beat consonant lead-in allocation, and vowel/coda
//! frame conservation for `TechSinger` Stage-1 acoustic inference.

use alloc::{vec, vec::Vec};

use super::vocoder_nsf::{SVS_HOP_SAMPLES, SVS_VOCODER_SR_HZ};

/// Leading and trailing `<SP>` context pad frames (`16` frames ≈ `85.3 ms` at `48 kHz / 256`).
pub const CONTEXT_PAD_FRAMES: usize = 16;
/// Sub-phrase audio kept before the first note start so its onset consonants can lead in.
pub const SUBPHRASE_PREROLL_FRAMES: usize = 12;
/// Maximum fraction of a note's frame budget allocated to onset/coda consonants (`0.46`).
const MAX_CONSONANT_FRAME_SHARE: f32 = 0.46;
/// Maximum frame count (`14` frames ≈ `74.7 ms` at `48 kHz / 256`) per general consonant.
pub const MAX_SINGLE_CONSONANT_FRAMES: usize = 14;
/// Largest share of a note that the next note's onset consonants may borrow from its tail.
const MAX_ONSET_BORROW_SHARE: f32 = 0.36;
/// Hard ceiling (`11` frames ≈ `58.7 ms`) on frames borrowed from an immediately preceding note.
const MAX_ONSET_LEAD_FRAMES: usize = 11;
/// Minimum protected body frames (`13` frames ≈ `69.3 ms`) preserved on short notes before lending
/// tail frames to the following note's onset consonant (prevents 16th-note vowel collapse).
pub const MIN_PROTECTED_VOWEL_FRAMES: usize = 13;
/// Minimum note length (`15` frames ≈ `80.0 ms`) enabling minimum onset duration floors.
const ONSET_FLOOR_MIN_NOTE_FRAMES: usize = 15;
/// Minimum note length (`20` frames ≈ `106.7 ms`) enabling full 5-frame affricate onset floor.
const AFFRICATE_FULL_MIN_NOTE_FRAMES: usize = 20;
/// Shortest English voiced dental onset (`DH` in `"the"`, `"their"`): `4` frames (`21.3 ms`)
/// clears `RFPostnet`'s `k = 5` conv width so `"through the"` never elides to `"through a"`.
pub const DENTAL_ONSET_MIN_FRAMES: usize = 4;
/// Maximum frames (`5` frames ≈ `26.7 ms`) for English voiced dental `DH` (`"the"`, `"their"`),
/// preventing prolonged `8–11`-frame `"z"`-colored frication buzz.
pub const MAX_DENTAL_ONSET_FRAMES: usize = 5;
/// Shortest Japanese alveolar flap onset (`ra/ri/ru/re/ro/ryu` -> `"L"`): `4` frames (`21.3 ms`)
/// clears `k = 5` decoder convolution smoothing without slowing into an English lateral `/l/`.
pub const TAP_ONSET_MIN_FRAMES: usize = 4;
/// Maximum frames (`5` frames ≈ `26.7 ms`) for Japanese alveolar flap onsets.
pub const MAX_TAP_ONSET_FRAMES: usize = 5;
/// Maximum frames (`5` frames ≈ `26.7 ms`) for palatal glide `Y` inside onset clusters (`"ryu"`, `"kya"`).
pub const MAX_PALATAL_GLIDE_CLUSTER_FRAMES: usize = 5;
/// Full affricate onset floor (`JH` | `CH` at note onset on notes `>= 20` frames).
const AFFRICATE_ONSET_MIN_FRAMES: usize = 5;
/// Maximum frames (`11` frames ≈ `58.7 ms`) for postalveolar affricate onsets (`JH`, `CH`).
const MAX_AFFRICATE_ONSET_FRAMES: usize = 11;
/// Shortest fricative/aspirate onset (`HH`, `SH`, `S`, `F`, `TH`, `Z`, `V` on notes `>= 15` frames).
const FRICATIVE_ONSET_MIN_FRAMES: usize = 3;

/// Syllable-position metadata passed to [`PhonemeRole::classify`].
#[derive(Debug, Clone, Copy)]
pub struct PhoneClassifyContext {
    /// Index of this phoneme inside its syllable (`0..phone_count`).
    pub p_pos: usize,
    /// Index of the first vocalic nucleus inside this syllable, if any.
    pub first_vowel: Option<usize>,
    /// Whether this phoneme is a vocalic nucleus.
    pub is_vowel: bool,
    /// Whether this syllable begins with a Japanese alveolar flap (`ra/ri/ru/re/ro/ryu`).
    pub tap_onset: bool,
}

/// Phonetic manner and syllable-position class governing duration bounds in [`plan_snapped_phoneme_frames`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhonemeRole {
    /// Sustained vocalic nucleus (`ARPAbet` vowel or Pinyin rime).
    Vowel,
    /// Initial voiced dental fricative (`DH` at `p_pos == 0`): `4..=5` frames.
    DentalOnset,
    /// Initial Japanese alveolar tap (`JapaneseOnset::R -> "L"` at `p_pos == 0`): `4..=5` frames.
    TapOnset,
    /// Pre-vocalic palatal glide inside an onset cluster (`Y` at `p_pos > 0`): `<= 5` frames.
    PalatalGlideCluster,
    /// Initial postalveolar affricate (`JH` | `CH` at `p_pos == 0`): `5..=11` (or `3..=11`) frames.
    AffricateOnset,
    /// Initial fricative or aspirate (`HH` | `SH` | `S` | `F` | `TH` | `Z` | `V`): `3..=14` frames.
    FricativeOnset,
    /// General consonant (stops, nasals, liquids, glides, codas, or `<SP>`): `1..=14` frames,
    /// preserving `TechSinger`'s trained neural duration ratios across clusters and codas.
    OtherConsonant,
}

impl PhonemeRole {
    /// Returns `true` when this role is a sustained vocalic nucleus.
    #[inline]
    #[must_use]
    pub const fn is_vowel(self) -> bool {
        matches!(self, Self::Vowel)
    }

    /// Classifies `phone` given its syllable-position context `ctx`.
    #[must_use]
    pub const fn classify(phone: &str, ctx: PhoneClassifyContext) -> Self {
        if ctx.is_vowel {
            return Self::Vowel;
        }
        let Some(first_vowel) = ctx.first_vowel else {
            return Self::OtherConsonant;
        };
        let bytes = phone.as_bytes();
        if ctx.p_pos < first_vowel {
            if ctx.p_pos == 0 {
                if ctx.tap_onset {
                    return Self::TapOnset;
                }
                return match bytes {
                    b"DH" => Self::DentalOnset,
                    b"JH" | b"CH" => Self::AffricateOnset,
                    b"HH" | b"SH" | b"S" | b"F" | b"TH" | b"Z" | b"V" => Self::FricativeOnset,
                    _ => Self::OtherConsonant,
                };
            }
            if matches!(bytes, b"Y") {
                return Self::PalatalGlideCluster;
            }
        }
        Self::OtherConsonant
    }

    #[inline]
    #[must_use]
    const fn onset_bounds(self, target_f: usize) -> (usize, usize) {
        let has_floor = target_f >= ONSET_FLOOR_MIN_NOTE_FRAMES;
        match self {
            Self::DentalOnset => (
                if has_floor {
                    DENTAL_ONSET_MIN_FRAMES
                } else {
                    1
                },
                MAX_DENTAL_ONSET_FRAMES,
            ),
            Self::TapOnset => (
                if has_floor { TAP_ONSET_MIN_FRAMES } else { 1 },
                MAX_TAP_ONSET_FRAMES,
            ),
            Self::PalatalGlideCluster => (1, MAX_PALATAL_GLIDE_CLUSTER_FRAMES),
            Self::AffricateOnset => {
                let min_f = if target_f >= AFFRICATE_FULL_MIN_NOTE_FRAMES {
                    AFFRICATE_ONSET_MIN_FRAMES
                } else if has_floor {
                    FRICATIVE_ONSET_MIN_FRAMES
                } else {
                    1
                };
                (min_f, MAX_AFFRICATE_ONSET_FRAMES)
            }
            Self::FricativeOnset => (
                if has_floor {
                    FRICATIVE_ONSET_MIN_FRAMES
                } else {
                    1
                },
                MAX_SINGLE_CONSONANT_FRAMES,
            ),
            Self::Vowel | Self::OtherConsonant => (1, MAX_SINGLE_CONSONANT_FRAMES),
        }
    }

    #[inline]
    #[must_use]
    const fn body_bounds(self, _body_f: usize) -> (usize, usize) {
        match self {
            Self::PalatalGlideCluster => (1, MAX_PALATAL_GLIDE_CLUSTER_FRAMES),
            _ => (1, MAX_SINGLE_CONSONANT_FRAMES),
        }
    }
}

/// Snaps `pred_f` phoneme durations onto exact score-grid frame budgets while placing onset
/// consonants ahead of each vowel beat and preserving full `CONTEXT_PAD_FRAMES` `<SP>` context.
///
/// Returns `(ph_counts, lead_frames_per_group)`.
#[must_use]
pub fn plan_snapped_phoneme_frames(
    pred_f: &[f32],
    ph_roles: &[PhonemeRole],
    groups: &[(usize, usize, f32, bool)],
    lead_in_frames: usize,
) -> (Vec<usize>, Vec<usize>) {
    let t_txt = ph_roles.len();
    let eff_preroll = lead_in_frames.min(SUBPHRASE_PREROLL_FRAMES);
    let targets = snapped_group_frame_targets(groups);
    let mut ph_counts = vec![1usize; t_txt];
    let mut onset_frames = vec![0usize; groups.len()];
    let mut lead_frames = vec![0usize; groups.len()];
    let mut body_starts: Vec<usize> = groups.iter().map(|&(g0, ..)| g0).collect();

    for (gi, &(g0, g1, _, is_pad)) in groups.iter().enumerate() {
        if is_pad || g1.saturating_sub(g0) < 2 {
            continue;
        }
        let Some(first_vowel) = (g0..g1).find(|&i| ph_roles[i].is_vowel()) else {
            continue;
        };
        let target_f = targets[gi];
        let c_scale = consonant_frame_scale(
            &pred_f[g0..g1],
            &ph_roles[g0..g1],
            target_f,
            MAX_CONSONANT_FRAME_SHARE,
        );
        let mut used = 0usize;
        for idx in g0..first_vowel {
            let (min_single, max_single) = ph_roles[idx].onset_bounds(target_f);
            let cf = consonant_frames_bounded(pred_f[idx], c_scale, min_single, max_single);
            ph_counts[idx] = cf;
            used += cf;
        }
        body_starts[gi] = first_vowel;
        let borrow_limit = if gi == 0 {
            0
        } else {
            let (_, prev_g1, _, prev_is_pad) = groups[gi - 1];
            if prev_is_pad && gi > 1 {
                0
            } else {
                onset_borrow_limit(
                    (prev_is_pad && gi == 1).then_some(eff_preroll),
                    targets[gi - 1],
                    onset_frames[gi - 1] - lead_frames[gi - 1],
                    prev_g1.saturating_sub(body_starts[gi - 1]).max(1),
                )
            }
        };
        let body_phones = g1 - first_vowel;
        let max_onset = borrow_limit + target_f.saturating_sub(body_phones);
        used = shrink_largest_to_budget(&mut ph_counts[g0..first_vowel], used, max_onset);
        onset_frames[gi] = used;
        lead_frames[gi] = used.min(borrow_limit);
    }

    for (gi, &(g0, g1, _, is_pad)) in groups.iter().enumerate() {
        let body_start = body_starts[gi];
        if is_pad {
            if gi == 0 {
                let first_lead = if lead_frames.len() > 1 {
                    lead_frames[1]
                } else {
                    0
                };
                ph_counts[body_start] = CONTEXT_PAD_FRAMES + eff_preroll.saturating_sub(first_lead);
            } else {
                ph_counts[body_start] = CONTEXT_PAD_FRAMES;
            }
            continue;
        }
        let body_phones = g1.saturating_sub(body_start).max(1);
        let lead_out = if gi + 1 < lead_frames.len() {
            lead_frames[gi + 1]
        } else {
            0
        };
        let body_f = (targets[gi] + lead_frames[gi])
            .saturating_sub(onset_frames[gi] + lead_out)
            .max(body_phones);
        let body_end = body_start + body_phones;
        let c_scale = consonant_frame_scale(
            &pred_f[g0..g1],
            &ph_roles[g0..g1],
            targets[gi],
            MAX_CONSONANT_FRAME_SHARE,
        );
        distribute_body_frames(
            &mut ph_counts[body_start..body_end],
            &pred_f[body_start..body_end],
            &ph_roles[body_start..body_end],
            c_scale,
            body_f,
        );
    }
    (ph_counts, lead_frames)
}

fn snapped_group_frame_targets(groups: &[(usize, usize, f32, bool)]) -> Vec<usize> {
    let mut targets = Vec::with_capacity(groups.len());
    let mut active_acc_sec = 0.0_f32;
    let mut prev_active_end = 0usize;
    for &(g0, g1, dur_s, is_pad) in groups {
        if is_pad {
            targets.push(CONTEXT_PAD_FRAMES);
            continue;
        }
        let ph_len = g1.saturating_sub(g0).max(1);
        active_acc_sec += dur_s;
        let end_f =
            libm::roundf(active_acc_sec * SVS_VOCODER_SR_HZ / (SVS_HOP_SAMPLES as f32)) as usize;
        let target_f = end_f.saturating_sub(prev_active_end).max(ph_len);
        prev_active_end += target_f;
        targets.push(target_f);
    }
    targets
}

fn consonant_frame_scale(
    pred_f: &[f32],
    roles: &[PhonemeRole],
    budget_f: usize,
    share: f32,
) -> f32 {
    let c_sum: f32 = pred_f
        .iter()
        .zip(roles)
        .filter(|&(_, &role)| !role.is_vowel())
        .map(|(&frames, _)| frames)
        .sum();
    if c_sum > 0.0 {
        (share * (budget_f as f32) / c_sum).min(1.0)
    } else {
        1.0
    }
}

fn consonant_frames_bounded(
    pred_frames: f32,
    c_scale: f32,
    min_frames: usize,
    max_single: usize,
) -> usize {
    (libm::roundf(pred_frames * c_scale).max(min_frames as f32) as usize).min(max_single)
}

fn onset_borrow_limit(
    pad_lead_in_frames: Option<usize>,
    target_f: usize,
    onset_frames_inside: usize,
    body_phones: usize,
) -> usize {
    if let Some(lead_in_frames) = pad_lead_in_frames {
        return lead_in_frames.min(SUBPHRASE_PREROLL_FRAMES);
    }
    let protected_body = body_phones.max(MIN_PROTECTED_VOWEL_FRAMES);
    let share_limit =
        ((MAX_ONSET_BORROW_SHARE * (target_f as f32)) as usize).min(MAX_ONSET_LEAD_FRAMES);
    share_limit.min(target_f.saturating_sub(onset_frames_inside.saturating_add(protected_body)))
}

fn shrink_largest_to_budget(counts: &mut [usize], mut used: usize, budget: usize) -> usize {
    while used > budget {
        let Some(longest) = (0..counts.len())
            .filter(|&i| counts[i] > 1)
            .max_by_key(|&i| counts[i])
        else {
            break;
        };
        counts[longest] -= 1;
        used -= 1;
    }
    used
}

fn distribute_body_frames(
    counts: &mut [usize],
    pred_f: &[f32],
    roles: &[PhonemeRole],
    c_scale: f32,
    body_f: usize,
) {
    if counts.len() == 1 {
        counts[0] = body_f;
        return;
    }
    let num_vowels = roles.iter().filter(|&&role| role.is_vowel()).count();
    let mut used_c = 0usize;
    for (idx, count) in counts.iter_mut().enumerate() {
        if roles[idx].is_vowel() {
            *count = 0;
        } else {
            let (min_c, max_c) = roles[idx].body_bounds(body_f);
            *count = consonant_frames_bounded(pred_f[idx], c_scale, min_c, max_c);
            used_c += *count;
        }
    }
    let consonant_budget = body_f.saturating_sub(num_vowels);
    while used_c > consonant_budget {
        let Some(longest) = (0..counts.len())
            .filter(|&i| !roles[i].is_vowel() && counts[i] > 1)
            .max_by_key(|&i| counts[i])
        else {
            break;
        };
        counts[longest] -= 1;
        used_c -= 1;
    }
    let Some(first_vowel) = roles.iter().position(|&role| role.is_vowel()) else {
        counts[0] += body_f.saturating_sub(used_c);
        return;
    };
    let v_sum: f32 = pred_f
        .iter()
        .zip(roles)
        .filter(|&(_, &role)| role.is_vowel())
        .map(|(&frames, _)| frames.max(0.0))
        .sum();
    let rem_v = body_f.saturating_sub(used_c).max(num_vowels);
    let mut sum_all = used_c;
    for (idx, count) in counts.iter_mut().enumerate() {
        if roles[idx].is_vowel() {
            *count = libm::roundf((pred_f[idx].max(0.0) / v_sum.max(1.0e-5)) * (rem_v as f32))
                .max(1.0) as usize;
            sum_all += *count;
        }
    }
    if sum_all < body_f {
        counts[first_vowel] += body_f - sum_all;
        return;
    }
    while sum_all > body_f {
        let Some(longest) = (0..counts.len())
            .filter(|&i| roles[i].is_vowel() && counts[i] > 1)
            .max_by_key(|&i| counts[i])
        else {
            break;
        };
        counts[longest] -= 1;
        sum_all -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_plan_snapped_phoneme_frames_preserves_full_sp_pad_and_vowel_grid() {
        // `<SP>` + `["SH", "AY1", "N"]` (0.40s = 75f) + `["N", "AY1", "T"]` (0.40s = 75f) + `<SP>`
        let pred_f = [16.0_f32, 11.0, 48.0, 10.0, 10.0, 50.0, 11.0, 16.0];
        let roles = [
            PhonemeRole::OtherConsonant,
            PhonemeRole::FricativeOnset,
            PhonemeRole::Vowel,
            PhonemeRole::OtherConsonant,
            PhonemeRole::OtherConsonant,
            PhonemeRole::Vowel,
            PhonemeRole::OtherConsonant,
            PhonemeRole::OtherConsonant,
        ];
        let groups = [
            (0, 1, 0.085, true),
            (1, 4, 0.40, false),
            (4, 7, 0.40, false),
            (7, 8, 0.085, true),
        ];
        let (counts, leads) = plan_snapped_phoneme_frames(&pred_f, &roles, &groups, 12);

        assert!(counts[0] >= CONTEXT_PAD_FRAMES);
        assert_eq!(counts[7], CONTEXT_PAD_FRAMES);
        assert_eq!(counts[0] + counts[1], CONTEXT_PAD_FRAMES + 12);
        assert_eq!(
            counts[0] + counts[1] + counts[2] + counts[3] + counts[4],
            CONTEXT_PAD_FRAMES + 12 + 75
        );
        let total: usize = counts.iter().sum();
        assert_eq!(total - 2 * CONTEXT_PAD_FRAMES, 12 + 75 + 75);
        assert!(leads[2] > 0 && leads[2] <= MAX_ONSET_LEAD_FRAMES);
    }

    #[test]
    fn test_short_sixteenth_note_protects_vowel_core_and_conserves_tiny_notes() {
        let pred_f = [16.0_f32, 6.0, 12.0, 10.0, 42.0, 16.0];
        let roles = [
            PhonemeRole::OtherConsonant,
            PhonemeRole::OtherConsonant,
            PhonemeRole::Vowel,
            PhonemeRole::FricativeOnset,
            PhonemeRole::Vowel,
            PhonemeRole::OtherConsonant,
        ];
        let groups = [
            (0, 1, 0.085, true),
            (1, 3, 0.090, false),
            (3, 5, 0.270, false),
            (5, 6, 0.085, true),
        ];
        let (counts, leads) = plan_snapped_phoneme_frames(&pred_f, &roles, &groups, 8);
        assert!(
            counts[2] >= MIN_PROTECTED_VOWEL_FRAMES,
            "16th-note vowel starved below {MIN_PROTECTED_VOWEL_FRAMES}: counts={counts:?}, leads={leads:?}"
        );

        let short_groups = [
            (0, 1, 0.085, true),
            (1, 3, 0.080, false),
            (3, 5, 0.270, false),
            (5, 6, 0.085, true),
        ];
        let (zero_pre_counts, zero_pre_leads) =
            plan_snapped_phoneme_frames(&pred_f, &roles, &short_groups, 0);
        assert_eq!(zero_pre_leads[2], 0);
        assert_eq!(zero_pre_counts[1] + zero_pre_counts[2], 15);

        let tiny_groups = [
            (0, 1, 0.085, true),
            (1, 3, 0.040, false),
            (3, 5, 0.270, false),
            (5, 6, 0.085, true),
        ];
        let (tiny_counts, tiny_leads) =
            plan_snapped_phoneme_frames(&pred_f, &roles, &tiny_groups, 0);
        assert_eq!(tiny_leads[2], 0);
        let expected_tiny: usize =
            2 * CONTEXT_PAD_FRAMES + (libm::roundf((0.040 + 0.270) * 48_000.0 / 256.0) as usize);
        assert_eq!(tiny_counts.iter().sum::<usize>(), expected_tiny);
    }

    const fn role_of(
        phone: &str,
        p_pos: usize,
        first_vowel: Option<usize>,
        is_vowel: bool,
        tap_onset: bool,
    ) -> PhonemeRole {
        PhonemeRole::classify(
            phone,
            PhoneClassifyContext {
                p_pos,
                first_vowel,
                is_vowel,
                tap_onset,
            },
        )
    }

    #[test]
    fn test_tap_dental_palatal_cluster_affricate_and_native_coda_bounds() {
        assert_eq!(MAX_PALATAL_GLIDE_CLUSTER_FRAMES, 5);
        assert_eq!(MAX_AFFRICATE_ONSET_FRAMES, 11);
        let groups = [
            (0, 1, 0.085, true),
            (1, 4, 0.36, false),
            (4, 6, 0.36, false),
            (6, 8, 0.36, false),
            (8, 9, 0.085, true),
        ];
        let roles = [
            role_of("<SP>", 0, None, false, false),
            role_of("L", 0, Some(2), false, true),
            role_of("Y", 1, Some(2), false, true),
            role_of("UW1", 2, Some(2), true, true),
            role_of("DH", 0, Some(1), false, false),
            role_of("AH0", 1, Some(1), true, false),
            role_of("JH", 0, Some(1), false, false),
            role_of("AA1", 1, Some(1), true, false),
            role_of("<SP>", 0, None, false, false),
        ];
        assert_eq!(roles[1], PhonemeRole::TapOnset);
        assert_eq!(roles[2], PhonemeRole::PalatalGlideCluster);
        assert_eq!(roles[4], PhonemeRole::DentalOnset);
        assert_eq!(roles[6], PhonemeRole::AffricateOnset);

        let hi_pred = [16.0_f32, 9.0, 11.0, 48.0, 10.0, 56.0, 15.0, 52.0, 16.0];
        let (hi_counts, _) = plan_snapped_phoneme_frames(&hi_pred, &roles, &groups, 12);
        assert_eq!(hi_counts[1], MAX_TAP_ONSET_FRAMES);
        assert_eq!(hi_counts[2], MAX_PALATAL_GLIDE_CLUSTER_FRAMES);
        assert_eq!(hi_counts[4], MAX_DENTAL_ONSET_FRAMES);
        assert_eq!(hi_counts[6], MAX_AFFRICATE_ONSET_FRAMES);

        let lo_pred = [16.0_f32, 1.5, 5.0, 55.0, 1.5, 60.0, 2.0, 60.0, 16.0];
        let (lo_counts, _) = plan_snapped_phoneme_frames(&lo_pred, &roles, &groups, 12);
        assert_eq!(lo_counts[1], TAP_ONSET_MIN_FRAMES);
        assert_eq!(lo_counts[4], DENTAL_ONSET_MIN_FRAMES);
        assert_eq!(lo_counts[6], AFFRICATE_ONSET_MIN_FRAMES);

        // Both internal (`"name"`) and phrase-final (`"flame"`, `"ten"`) nasal codas preserve
        // trained `1..=14` ratios while conserving exact active duration.
        let flame_dur = (91.0 * (SVS_HOP_SAMPLES as f32)) / SVS_VOCODER_SR_HZ;
        let flame_groups = [
            (0, 1, 0.085, true),
            (1, 4, flame_dur, false),
            (4, 8, flame_dur, false),
            (8, 9, 0.085, true),
        ];
        let flame_roles = [
            role_of("<SP>", 0, None, false, false),
            role_of("N", 0, Some(1), false, false),
            role_of("EY1", 1, Some(1), true, false),
            role_of("M", 2, Some(1), false, false),
            role_of("F", 0, Some(2), false, false),
            role_of("L", 1, Some(2), false, false),
            role_of("EY1", 2, Some(2), true, false),
            role_of("M", 3, Some(2), false, false),
            role_of("<SP>", 0, None, false, false),
        ];
        assert_eq!(flame_roles[3], PhonemeRole::OtherConsonant);
        assert_eq!(flame_roles[7], PhonemeRole::OtherConsonant);
        for (int_m_pred, fin_m_pred) in [(4.0_f32, 4.0_f32), (22.0, 22.0)] {
            let pf = [
                16.0, 6.0, 70.0, int_m_pred, 6.0, 5.0, 68.0, fin_m_pred, 16.0,
            ];
            let (fc, _) = plan_snapped_phoneme_frames(&pf, &flame_roles, &flame_groups, 12);
            assert!((1..=MAX_SINGLE_CONSONANT_FRAMES).contains(&fc[3]));
            assert!((1..=MAX_SINGLE_CONSONANT_FRAMES).contains(&fc[7]));
            assert_eq!(fc.iter().sum::<usize>() - 2 * CONTEXT_PAD_FRAMES, 12 + 182);
        }
    }
}
