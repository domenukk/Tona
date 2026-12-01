//! Advisory findings of the listening report.
//!
//! Findings point at a place (section, bars, parts) and say what was measured. They are
//! prompts for listening and musical judgement, never a score to optimise: a breakdown may be
//! meant to be dark, a clash may be the hook.

mod continuity;
#[cfg(test)]
mod tests;

use alloc::{format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use self::continuity::continuity_findings;
use super::{
    arrangement::{RepeatedSection, SectionSpan, StaticStretch},
    balance::{Audibility, BLENDED_RATIO_DB, PartLevel, band_owner, main_band_index},
    harmony::{Clash, ClashInterval},
    meter::{BAND_CENTERS_HZ, SILENCE_DB},
    notes::PartRole,
    report::{PartSummary, SectionProfile},
};
use crate::{
    analysis::tonal::{
        MAX_HF_SLOPE_DB_PER_OCT, MAX_LOW_MID_EXCESS_DB, MIN_AIR_REL_DB, MIN_HF_SLOPE_DB_PER_OCT,
        MIN_STEREO_WIDTH,
    },
    types::ScheduledEvent,
};

/// Sections quieter than the loudest one by more than this are not judged on tone (quiet
/// intros and breakdowns are meant to sound different).
pub const TONAL_JUDGED_WITHIN_LU: f64 = 12.0;
/// Sections within this margin of the loudest section represent the track's primary peak
/// energy; tonal defects here escalate to [`Severity::Warning`].
pub const TONAL_PRIMARY_WINDOW_LU: f64 = 1.5;
/// Slope deficit beyond `MIN_HF_SLOPE_DB_PER_OCT` / `MAX_HF_SLOPE_DB_PER_OCT` that escalates
/// a tonal defect to [`Severity::Warning`] regardless of section loudness.
pub const SEVERE_HF_SLOPE_MARGIN_DB_PER_OCT: f64 = 1.0;
/// Low-mid buildup margin above `MAX_LOW_MID_EXCESS_DB` that escalates to [`Severity::Warning`].
pub const SEVERE_LOW_MID_EXCESS_MARGIN_DB: f64 = 2.0;
/// 16 kHz air deficit beyond `MIN_AIR_REL_DB` that escalates to [`Severity::Warning`].
pub const SEVERE_AIR_DEFICIT_MARGIN_DB: f64 = 4.0;
/// Stereo-width deficit below `MIN_STEREO_WIDTH` that escalates to [`Severity::Warning`].
pub const SEVERE_WIDTH_DEFICIT_MARGIN: f64 = 0.08;
/// Song-wide spread of section loudness below which the arc reads as flat.
pub const FLAT_ARC_MAX_RANGE_LU: f64 = 3.0;
/// Loudness rise below which a section that adds parts reads as no lift.
pub const WEAK_LIFT_MAX_RISE_LU: f64 = 0.5;
/// Summed clash weight (beats x velocity x harshness) of one part pair in one section that is
/// worth a look.
pub const CLASH_NOTICE_WEIGHT: f64 = 2.0;
/// Summed clash weight that is likely audible as a mistake.
pub const CLASH_WARNING_WEIGHT: f64 = 6.0;
/// Maximum number of deduplicated `info · voicing rub` findings emitted per report.
pub const MAX_VOICING_RUB_INFOS: usize = 2;
/// Solo loudness within this many LU of the full section mix flags the part as dominant.
pub const DOMINANT_PART_WITHIN_LU: f64 = 1.0;
/// Minimum gap (LU) below the section mix at which a soloed melody part is judged buried.
pub const BURIED_LEAD_MIN_UNDER_MIX_LU: f64 = 6.0;
/// Maximum mute-one loudness drop (LU) at which a quiet melody part is flagged as a buried lead.
pub const BURIED_LEAD_MAX_MUTE_DROP_LU: f64 = 1.0;
/// Lowest acceptable solo L/R phase correlation on a pitched part before it is mono-unsafe.
pub const MIN_SOLO_CORRELATION: f64 = 0.30;
/// Bar roughness above which a voicing reads as a cluster (calibrated in the harmony tests:
/// multi-instrument triads score ~0.010-0.011, semitone clusters >= 0.015).
pub const ROUGH_VOICING_THRESHOLD: f64 = 0.013;
/// Notes a part needs in a section before its velocity spread is judged.
pub const MIN_NOTES_FOR_DYNAMICS: usize = 16;
/// Velocity range (max - min) below which a melodic line plays at one level.
pub const FLAT_VELOCITY_RANGE: f32 = 0.1;
/// Clash examples quoted per finding.
const CLASH_EXAMPLES: usize = 3;
/// Margin above [`SILENCE_DB`] within which a reading is treated as silence.
const SILENCE_MARGIN_DB: f64 = 1.0;

/// How much attention a finding deserves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Warning,
    Notice,
    Info,
}

impl Severity {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Warning => "warning",
            Self::Notice => "notice",
            Self::Info => "info",
        }
    }
}

/// What a finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    DominantPart,
    MonoUnsafePart,
    BuriedLead,
    BuriedPart,
    MaskedMelody,
    FlatArc,
    WeakLift,
    RepeatedSection,
    StaticStretch,
    HarmonyDropout,
    AbruptFilterJump,
    HarmonicClash,
    HarmonicRhythmMismatch,
    VoicingRub,
    RoughVoicing,
    Dull,
    Harsh,
    Muddy,
    NoAir,
    Narrow,
    FlatDynamics,
}

impl FindingKind {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::DominantPart => "dominant part",
            Self::MonoUnsafePart => "mono-unsafe part",
            Self::BuriedLead => "buried lead",
            Self::BuriedPart => "buried part",
            Self::MaskedMelody => "masked melody",
            Self::FlatArc => "flat arc",
            Self::WeakLift => "weak lift",
            Self::RepeatedSection => "repeated section",
            Self::StaticStretch => "static stretch",
            Self::HarmonyDropout => "harmony dropout",
            Self::AbruptFilterJump => "abrupt filter jump",
            Self::HarmonicClash => "harmonic clash",
            Self::HarmonicRhythmMismatch => "harmonic rhythm mismatch",
            Self::VoicingRub => "voicing rub",
            Self::RoughVoicing => "rough voicing",
            Self::Dull => "dull",
            Self::Harsh => "harsh",
            Self::Muddy => "muddy",
            Self::NoAir => "no air",
            Self::Narrow => "narrow",
            Self::FlatDynamics => "flat dynamics",
        }
    }

    /// Musical options to consider (not a recipe).
    #[must_use]
    pub const fn advice(self) -> &'static str {
        match self {
            Self::DominantPart => {
                "pull the part's gain or filter back so it leaves headroom for the rest of the mix"
            }
            Self::MonoUnsafePart => {
                "reduce stereo width, chorus depth or Haas delay so the part holds up in mono"
            }
            Self::BuriedLead => {
                "raise its fader or Voice/synth gain by 3-6 dB, or duck competing midrange parts (chords, brass, rhythm synths) from the lead"
            }
            Self::BuriedPart => {
                "listen with and without it; give it its own register, rhythm or level, or cut it"
            }
            Self::MaskedMelody => {
                "make room for the line: move the masking part to another register, thin it, or duck it"
            }
            Self::FlatArc => {
                "give sections different sizes: strip verses, add layers and width to choruses"
            }
            Self::WeakLift => {
                "the new parts do not make the section bigger; check bus compression and limiting, or lift by contrast (drop parts before the section)"
            }
            Self::RepeatedSection => {
                "develop the repeat: new counter-melody, variation in drums or bass, different voicing"
            }
            Self::StaticStretch => {
                "add movement: a fill, a filter or arrangement change every 4 or 8 bars, a call and response"
            }
            Self::HarmonyDropout => {
                "extend the chord/bass patterns across the full section (or add a fill/pad bed) so the harmonic foundation does not vanish mid-section"
            }
            Self::AbruptFilterJump => {
                "start the filter ramp from the previous section's ending cutoff (or omit from: on .open/.close) so the cutoff does not step-jump at the boundary"
            }
            Self::HarmonicClash => {
                "check the held notes against each other; revoice the chord or change the melody note if it is not intended"
            }
            Self::VoicingRub => {
                "standard 7th/9th chord-tone rub; invert or spread only if it sounds cloudy in context"
            }
            Self::RoughVoicing => "spread the voicing (open triads, fewer seconds in the low mids)",
            Self::Dull => "open filters or brighten the parts that carry the top end",
            Self::Harsh => "tame 2-8 kHz on the brightest part rather than on the master",
            Self::Muddy => "clear 200-500 Hz: high-pass or thin the parts that pile up there",
            Self::NoAir => "let cymbals and pads reach above 10 kHz",
            Self::Narrow => "widen pads, FX or doubles above 300 Hz; keep bass and kick centred",
            Self::FlatDynamics => "shape the line with velocity accents and ghost notes",
            Self::HarmonicRhythmMismatch => {
                "align bass and arpeggio root changes with the bar-level chord progression, or slow the fast root cycle to match the harmony"
            }
        }
    }
}

/// One advisory finding with its location and evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub kind: FindingKind,
    pub severity: Severity,
    pub section: Option<String>,
    /// 1-based inclusive bar range.
    pub bars: (usize, usize),
    pub parts: Vec<String>,
    pub detail: String,
    pub advice: String,
}

impl Finding {
    pub(super) fn new(
        kind: FindingKind,
        severity: Severity,
        span: &SectionSpan,
        detail: String,
    ) -> Self {
        Self {
            kind,
            severity,
            section: Some(span.name.clone()),
            bars: (span.start_bar + 1, span.end_bar),
            parts: Vec::new(),
            detail,
            advice: kind.advice().into(),
        }
    }

    pub(super) fn with_parts(mut self, parts: Vec<String>) -> Self {
        self.parts = parts;
        self
    }
}

/// Everything findings are derived from.
#[derive(Debug)]
pub struct FindingInputs<'a> {
    pub sections: &'a [SectionProfile],
    pub parts: &'a [PartSummary],
    pub part_bars_playing: &'a [Vec<bool>],
    pub events: &'a [ScheduledEvent],
    pub first_bar: usize,
    pub clashes: &'a [Clash],
    pub bar_roughness: &'a [(usize, f64)],
    pub static_stretches: &'a [StaticStretch],
    pub repeated_sections: &'a [RepeatedSection],
}

/// Derives all findings in 4/4, most important first.
#[must_use]
pub fn derive_findings(inputs: &FindingInputs<'_>) -> Vec<Finding> {
    derive_findings_with_grid(inputs, &super::meter::SongMeterGrid::four_four())
}

/// Derives all findings on `grid`, most important first.
#[must_use]
pub fn derive_findings_with_grid(
    inputs: &FindingInputs<'_>,
    grid: &super::meter::SongMeterGrid,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    balance_findings(inputs.sections, &mut findings);
    arc_findings(inputs.sections, &mut findings);
    repetition_findings(inputs, &mut findings);
    continuity_findings(inputs, grid, &mut findings);
    clash_findings(inputs.sections, inputs.clashes, grid, &mut findings);
    roughness_findings(inputs.sections, inputs.bar_roughness, &mut findings);
    tonal_findings(inputs.sections, &mut findings);
    dynamics_findings(inputs.sections, &mut findings);
    findings.sort_by(|a, b| a.severity.cmp(&b.severity).then(a.bars.0.cmp(&b.bars.0)));
    findings
}

fn balance_findings(sections: &[SectionProfile], findings: &mut Vec<Finding>) {
    for section in sections {
        let carrier = melody_carrier(section);
        for level in &section.levels {
            if section.parts_playing.len() >= 2
                && let Some(solo_lufs) = level.solo_lufs
                && solo_lufs > SILENCE_DB + 1.0
                && section.loudness_lufs - solo_lufs <= DOMINANT_PART_WITHIN_LU
            {
                let detail = format!(
                    "{} solos at {solo_lufs:.1} LUFS against {:.1} LUFS for the full section ({:+.1} LU vs mix)",
                    level.part,
                    section.loudness_lufs,
                    solo_lufs - section.loudness_lufs
                );
                findings.push(
                    Finding::new(
                        FindingKind::DominantPart,
                        Severity::Warning,
                        &section.span,
                        detail,
                    )
                    .with_parts(alloc::vec![level.part.clone()]),
                );
            }
            if level.role.is_pitched()
                && level.solo_lufs.is_some_and(|lufs| lufs > SILENCE_DB + 1.0)
                && let Some(corr) = level.solo_correlation
                && corr < MIN_SOLO_CORRELATION
            {
                let detail = format!(
                    "{} has solo L/R correlation {corr:+.2} (below {:+.2})",
                    level.part, MIN_SOLO_CORRELATION
                );
                findings.push(
                    Finding::new(
                        FindingKind::MonoUnsafePart,
                        Severity::Warning,
                        &section.span,
                        detail,
                    )
                    .with_parts(alloc::vec![level.part.clone()]),
                );
            }
            if let Some(buried_lead) = buried_lead_finding(section, level, carrier) {
                findings.push(buried_lead);
                continue;
            }
            match level.audibility {
                Audibility::Buried | Audibility::Inaudible => {
                    if level.solo_lufs.is_some_and(|solo| {
                        section.loudness_lufs - solo <= BURIED_LEAD_MIN_UNDER_MIX_LU
                    }) {
                        continue;
                    }
                    let severity = if level.role == PartRole::Melody {
                        Severity::Warning
                    } else {
                        Severity::Notice
                    };
                    let detail = level.main_ratio_db.map_or_else(
                        || format!("muting {} changes nothing measurable", level.part),
                        |ratio| {
                            format!(
                                "{} sits {ratio:.0} dB under the rest at {} Hz, its strongest band; muting it changes loudness by {:.1} LU",
                                level.part,
                                level.main_band_hz.unwrap_or(0.0),
                                level.loudness_share_lu
                            )
                        },
                    );
                    findings.push(
                        Finding::new(FindingKind::BuriedPart, severity, &section.span, detail)
                            .with_parts(alloc::vec![level.part.clone()]),
                    );
                }
                Audibility::Blended if level.role == PartRole::Melody => {
                    let Some(band) = main_band_index(level) else {
                        continue;
                    };
                    let owner = band_owner(&section.levels, band, &level.part);
                    let detail = format!(
                        "{} is only {:.0} dB against the rest at {} Hz{}",
                        level.part,
                        level.main_ratio_db.unwrap_or(BLENDED_RATIO_DB),
                        BAND_CENTERS_HZ[band],
                        owner.map_or_else(String::new, |o| format!(
                            "; {} owns that band ({:+.0} dB)",
                            o.part,
                            o.band_ratio_db[band].unwrap_or(0.0)
                        ))
                    );
                    let mut parts = alloc::vec![level.part.clone()];
                    parts.extend(owner.map(|o| o.part.clone()));
                    findings.push(
                        Finding::new(
                            FindingKind::MaskedMelody,
                            Severity::Notice,
                            &section.span,
                            detail,
                        )
                        .with_parts(parts),
                    );
                }
                _ => {}
            }
        }
    }
}

/// The melody part that clearly carries a section: it adds at least
/// `BURIED_LEAD_MAX_MUTE_DROP_LU` when muted and solos within `BURIED_LEAD_MIN_UNDER_MIX_LU` of the
/// mix. The loudest such part (by solo loudness) wins.
fn melody_carrier(section: &SectionProfile) -> Option<&str> {
    section
        .levels
        .iter()
        .filter(|level| {
            level.role == PartRole::Melody
                && level.bars_playing > 0
                && level.loudness_share_lu >= BURIED_LEAD_MAX_MUTE_DROP_LU
        })
        .filter_map(|level| {
            let solo = level.solo_lufs?;
            (section.loudness_lufs - solo < BURIED_LEAD_MIN_UNDER_MIX_LU)
                .then_some((level.part.as_str(), solo))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(part, _)| part)
}

/// A buried melody part is a `warning` when nothing carries the section's melody. When another
/// melody part carries it, the buried part is usually a double or backing line, so it is reported
/// as a `notice` that names the carrier.
fn buried_lead_finding(
    section: &SectionProfile,
    level: &PartLevel,
    carrier: Option<&str>,
) -> Option<Finding> {
    if level.role != PartRole::Melody
        || level.bars_playing == 0
        || section.loudness_lufs <= SILENCE_DB + SILENCE_MARGIN_DB
        || carrier.is_some_and(|lead| lead == level.part)
    {
        return None;
    }
    let (severity, carried_by) = match carrier {
        Some(lead) => (
            Severity::Notice,
            format!(" while {lead} carries the melody"),
        ),
        None => (Severity::Warning, String::new()),
    };
    let solo_lufs = level.solo_lufs?;
    if level.loudness_share_lu >= BURIED_LEAD_MAX_MUTE_DROP_LU {
        return None;
    }
    if solo_lufs <= SILENCE_DB + SILENCE_MARGIN_DB {
        let detail = format!(
            "{} renders silent in solo ({} bars scheduled) against the {:.1} LUFS mix{carried_by}",
            level.part, level.bars_playing, section.loudness_lufs
        );
        return Some(
            Finding::new(FindingKind::BuriedLead, severity, &section.span, detail)
                .with_parts(alloc::vec![level.part.clone()]),
        );
    }
    let under_mix_lu = section.loudness_lufs - solo_lufs;
    if under_mix_lu < BURIED_LEAD_MIN_UNDER_MIX_LU {
        return None;
    }
    let detail = format!(
        "{} adds only {:+.1} LU and sits {under_mix_lu:.1} LU under the mix{carried_by}",
        level.part, level.loudness_share_lu
    );
    Some(
        Finding::new(FindingKind::BuriedLead, severity, &section.span, detail)
            .with_parts(alloc::vec![level.part.clone()]),
    )
}

fn arc_findings(sections: &[SectionProfile], findings: &mut Vec<Finding>) {
    let judged: Vec<&SectionProfile> = if sections.len() > 2 {
        sections[1..sections.len() - 1].iter().collect()
    } else {
        sections.iter().collect()
    };
    let loudest = judged
        .iter()
        .map(|s| s.loudness_lufs)
        .fold(f64::MIN, f64::max);
    let quietest = judged
        .iter()
        .map(|s| s.loudness_lufs)
        .fold(f64::MAX, f64::min);
    if judged.len() >= 3 && loudest - quietest < FLAT_ARC_MAX_RANGE_LU {
        let (Some(first), Some(last)) = (judged.first(), judged.last()) else {
            return;
        };
        let span = SectionSpan {
            name: String::from("whole song"),
            start_bar: first.span.start_bar,
            end_bar: last.span.end_bar,
        };
        findings.push(Finding::new(
            FindingKind::FlatArc,
            Severity::Warning,
            &span,
            format!(
                "all inner sections sit within {:.1} LU of each other ({quietest:.1} to {loudest:.1} LUFS)",
                loudest - quietest
            ),
        ));
    }
    for pair in sections.windows(2) {
        let (before, after) = (&pair[0], &pair[1]);
        let added: Vec<String> = after
            .parts_playing
            .iter()
            .filter(|part| !before.parts_playing.contains(part))
            .cloned()
            .collect();
        let rise = after.loudness_lufs - before.loudness_lufs;
        if added.len() >= 2 && rise < WEAK_LIFT_MAX_RISE_LU {
            findings.push(
                Finding::new(
                    FindingKind::WeakLift,
                    Severity::Notice,
                    &after.span,
                    format!(
                        "{} adds {} but its loudness changes by only {rise:+.1} LU over {}",
                        after.span.name,
                        added.join(", "),
                        before.span.name
                    ),
                )
                .with_parts(added),
            );
        }
    }
}

fn repetition_findings(inputs: &FindingInputs<'_>, findings: &mut Vec<Finding>) {
    for repeat in inputs.repeated_sections {
        let Some(section) = inputs
            .sections
            .iter()
            .find(|s| s.span.name == repeat.section)
        else {
            continue;
        };
        findings.push(Finding::new(
            FindingKind::RepeatedSection,
            Severity::Notice,
            &section.span,
            format!(
                "{:.0}% of {} replays {} from bar {} note for note",
                repeat.identical_share * 100.0,
                repeat.section,
                repeat.earlier_section,
                repeat.earlier_start_bar + 1
            ),
        ));
    }
    for stretch in inputs.static_stretches {
        let span = SectionSpan {
            name: section_name_at(inputs.sections, stretch.start_bar),
            start_bar: stretch.start_bar,
            end_bar: stretch.end_bar,
        };
        findings.push(Finding::new(
            FindingKind::StaticStretch,
            Severity::Notice,
            &span,
            format!(
                "the same 4-bar phrase plays {} times in a row with no change in any part",
                stretch.repeats
            ),
        ));
    }
}

pub(super) fn section_name_at(sections: &[SectionProfile], bar: usize) -> String {
    sections
        .iter()
        .find(|s| s.span.start_bar <= bar && bar < s.span.end_bar)
        .map_or_else(|| format!("bar {}", bar + 1), |s| s.span.name.clone())
}

fn clash_findings(
    sections: &[SectionProfile],
    clashes: &[Clash],
    grid: &super::meter::SongMeterGrid,
    findings: &mut Vec<Finding>,
) {
    let mut emitted_rubs: Vec<(String, String, ClashInterval)> = Vec::new();
    for section in sections {
        let in_section: Vec<&Clash> = clashes
            .iter()
            .filter(|c| {
                (section.span.start_bar..section.span.end_bar).contains(&c.bar_on_grid(grid))
            })
            .collect();
        let mut pairs: Vec<(&str, &str, ClashInterval, bool)> = Vec::new();
        for clash in &in_section {
            let key = (
                clash.part_a.as_str(),
                clash.part_b.as_str(),
                clash.interval,
                clash.voicing_rub,
            );
            if !pairs.contains(&key) {
                pairs.push(key);
            }
        }
        for (part_a, part_b, interval, voicing_rub) in pairs {
            let group: Vec<&&Clash> = in_section
                .iter()
                .filter(|c| {
                    c.part_a == part_a
                        && c.part_b == part_b
                        && c.interval == interval
                        && c.voicing_rub == voicing_rub
                })
                .collect();
            let weight: f64 = group.iter().map(|c| c.weight).sum();
            if weight < CLASH_NOTICE_WEIGHT {
                continue;
            }
            let examples: Vec<String> = group
                .iter()
                .take(CLASH_EXAMPLES)
                .map(|c| {
                    let (bar_num, beat_in_bar) = grid.bar_and_beat_1based(c.start_beat);
                    format!(
                        "bar {bar_num} beat {beat_in_bar:.1}: {} {} vs {} {} ({:.1} beats)",
                        c.part_a,
                        crate::theory::midi_to_note_name(f64::from(c.midi_a)),
                        c.part_b,
                        crate::theory::midi_to_note_name(f64::from(c.midi_b)),
                        c.overlap_beats
                    )
                })
                .collect();
            let mut parts = alloc::vec![String::from(part_a)];
            if part_b != part_a {
                parts.push(String::from(part_b));
            }
            if voicing_rub {
                let rub_key = (String::from(part_a), String::from(part_b), interval);
                if emitted_rubs.len() >= MAX_VOICING_RUB_INFOS || emitted_rubs.contains(&rub_key) {
                    continue;
                }
                emitted_rubs.push(rub_key);
                findings.push(
                    Finding::new(
                        FindingKind::VoicingRub,
                        Severity::Info,
                        &section.span,
                        format!(
                            "{} chord-tone rub held {} times (weight {weight:.1}); {}",
                            interval.label(),
                            group.len(),
                            examples.join("; ")
                        ),
                    )
                    .with_parts(parts),
                );
                continue;
            }
            let severity = if interval == ClashInterval::MinorSecond
                || (weight >= CLASH_WARNING_WEIGHT && interval != ClashInterval::MajorSeventh)
            {
                Severity::Warning
            } else {
                Severity::Notice
            };
            findings.push(
                Finding::new(
                    FindingKind::HarmonicClash,
                    severity,
                    &section.span,
                    format!(
                        "{} held {} times (weight {weight:.1}); {}",
                        interval.label(),
                        group.len(),
                        examples.join("; ")
                    ),
                )
                .with_parts(parts),
            );
        }
    }
}

fn roughness_findings(
    sections: &[SectionProfile],
    bar_roughness: &[(usize, f64)],
    findings: &mut Vec<Finding>,
) {
    for section in sections {
        let rough: Vec<(usize, f64)> = bar_roughness
            .iter()
            .copied()
            .filter(|(bar, value)| {
                (section.span.start_bar..section.span.end_bar).contains(bar)
                    && *value > ROUGH_VOICING_THRESHOLD
            })
            .collect();
        if rough.is_empty() {
            continue;
        }
        let worst = rough.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1));
        let detail = format!(
            "{} of {} bars score above {ROUGH_VOICING_THRESHOLD:.3} roughness{}",
            rough.len(),
            section.span.bars(),
            worst.map_or_else(String::new, |(bar, value)| format!(
                " (worst bar {}: {value:.3})",
                bar + 1
            ))
        );
        findings.push(Finding::new(
            FindingKind::RoughVoicing,
            Severity::Notice,
            &section.span,
            detail,
        ));
    }
}

fn tonal_findings(sections: &[SectionProfile], findings: &mut Vec<Finding>) {
    let loudest = sections
        .iter()
        .map(|s| s.loudness_lufs)
        .fold(f64::MIN, f64::max);
    let min_slope = f64::from(MIN_HF_SLOPE_DB_PER_OCT);
    let max_slope = f64::from(MAX_HF_SLOPE_DB_PER_OCT);
    let max_low_mid = f64::from(MAX_LOW_MID_EXCESS_DB);
    let min_air = f64::from(MIN_AIR_REL_DB);
    let min_width = f64::from(MIN_STEREO_WIDTH);

    for section in sections
        .iter()
        .filter(|s| loudest - s.loudness_lufs <= TONAL_JUDGED_WITHIN_LU)
    {
        let Some(tone) = &section.tone else {
            continue;
        };
        let is_primary = loudest - section.loudness_lufs <= TONAL_PRIMARY_WINDOW_LU;
        let checks = [
            (
                tone.hf_slope_db_per_oct < min_slope,
                tone.hf_slope_db_per_oct < min_slope - SEVERE_HF_SLOPE_MARGIN_DB_PER_OCT,
                FindingKind::Dull,
                format!("1-8 kHz falls {:.1} dB/oct", tone.hf_slope_db_per_oct),
            ),
            (
                tone.hf_slope_db_per_oct > max_slope,
                tone.hf_slope_db_per_oct > max_slope + SEVERE_HF_SLOPE_MARGIN_DB_PER_OCT,
                FindingKind::Harsh,
                format!("1-8 kHz rises {:+.1} dB/oct", tone.hf_slope_db_per_oct),
            ),
            (
                tone.low_mid_excess_db > max_low_mid,
                tone.low_mid_excess_db > max_low_mid + SEVERE_LOW_MID_EXCESS_MARGIN_DB,
                FindingKind::Muddy,
                format!(
                    "250-500 Hz sits {:+.1} dB over 1-2 kHz",
                    tone.low_mid_excess_db
                ),
            ),
            (
                tone.air_rel_db < min_air,
                tone.air_rel_db < min_air - SEVERE_AIR_DEFICIT_MARGIN_DB,
                FindingKind::NoAir,
                format!("16 kHz band is {:.1} dB under 1 kHz", tone.air_rel_db),
            ),
            (
                section.stereo_width < min_width,
                section.stereo_width < min_width - SEVERE_WIDTH_DEFICIT_MARGIN,
                FindingKind::Narrow,
                format!("side/mid ratio {:.2}", section.stereo_width),
            ),
        ];
        for (failed, severe, kind, detail) in checks {
            if failed {
                let severity = if is_primary || severe {
                    Severity::Warning
                } else {
                    Severity::Notice
                };
                findings.push(Finding::new(kind, severity, &section.span, detail));
            }
        }
    }
}

fn dynamics_findings(sections: &[SectionProfile], findings: &mut Vec<Finding>) {
    for section in sections {
        for stats in &section.part_dynamics {
            if stats.notes >= MIN_NOTES_FOR_DYNAMICS
                && stats.velocity_max - stats.velocity_min < FLAT_VELOCITY_RANGE
            {
                findings.push(
                    Finding::new(
                        FindingKind::FlatDynamics,
                        Severity::Info,
                        &section.span,
                        format!(
                            "{} plays {} notes between velocity {:.2} and {:.2}",
                            stats.part, stats.notes, stats.velocity_min, stats.velocity_max
                        ),
                    )
                    .with_parts(alloc::vec![stats.part.clone()]),
                );
            }
        }
    }
}
