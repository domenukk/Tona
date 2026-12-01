use alloc::vec::Vec;

use hashbrown::HashMap;

use super::*;
use crate::{
    analysis::listening::balance::PartLevel,
    types::constants::{
        EVENT_AUTOMATE, PARAM_END_BEAT, PARAM_FROM, PARAM_PARAMETER, PARAM_START_BEAT, PARAM_TO,
    },
};

fn dummy_section(name: &str, start_bar: usize, end_bar: usize) -> SectionProfile {
    SectionProfile {
        span: SectionSpan {
            name: name.into(),
            start_bar,
            end_bar,
        },
        start_secs: 0.0,
        loudness_lufs: -12.0,
        loudness_change_lu: None,
        stereo_width: 0.45,
        crest_db: Some(10.0),
        tone: None,
        parts_playing: Vec::new(),
        onsets_per_bar: 8.0,
        roughness: None,
        key: None,
        levels: Vec::new(),
        part_dynamics: Vec::new(),
    }
}

fn dummy_part(id: &str, role: PartRole) -> PartSummary {
    PartSummary {
        id: id.into(),
        role,
        module: "PolySynth".into(),
        notes: 16,
        lowest: None,
        highest: None,
        velocity_min: 0.6,
        velocity_max: 0.9,
        bars_playing: 8,
        distinct_bar_patterns: 1,
        rendered: false,
        solo_lufs: None,
        solo_correlation: None,
    }
}

fn filter_event(
    target_id: &str,
    param: &str,
    from_hz: f64,
    to_hz: f64,
    start_beat: f64,
    end_beat: f64,
) -> ScheduledEvent {
    let mut params = HashMap::new();
    params.insert(PARAM_PARAMETER.into(), serde_json::json!(param));
    params.insert(PARAM_FROM.into(), serde_json::json!(from_hz));
    params.insert(PARAM_TO.into(), serde_json::json!(to_hz));
    params.insert(PARAM_START_BEAT.into(), serde_json::json!(start_beat));
    params.insert(PARAM_END_BEAT.into(), serde_json::json!(end_beat));
    ScheduledEvent {
        time_in_beats: start_beat,
        target_id: target_id.into(),
        event_type: EVENT_AUTOMATE.into(),
        params,
        source_spans: alloc::vec::Vec::new(),
    }
}

fn run_derive(
    sections: &[SectionProfile],
    parts: &[PartSummary],
    part_bars_playing: &[Vec<bool>],
    events: &[ScheduledEvent],
) -> Vec<Finding> {
    derive_findings(&FindingInputs {
        sections,
        parts,
        part_bars_playing,
        events,
        first_bar: 0,
        clashes: &[],
        bar_roughness: &[],
        static_stretches: &[],
        repeated_sections: &[],
    })
}

#[test]
fn dominant_and_mono_unsafe_parts_emit_warnings() {
    let mut section = dummy_section("Drop", 0, 8);
    section.loudness_lufs = -11.0;
    section.parts_playing = alloc::vec!["kick".into(), "pad".into()];
    section.levels = alloc::vec![PartLevel {
        part: "pad".into(),
        role: PartRole::Harmony,
        bars_playing: 8,
        band_ratio_db: alloc::vec![None; 10],
        main_band_hz: Some(500.0),
        main_ratio_db: Some(-12.0),
        loudness_share_lu: 0.3,
        audibility: Audibility::Buried,
        solo_lufs: Some(-10.6),
        solo_correlation: Some(-0.43),
    }];
    let findings = run_derive(&[section], &[], &[], &[]);
    assert!(
        findings
            .iter()
            .any(|f| f.kind == FindingKind::DominantPart && f.severity == Severity::Warning),
        "expected DominantPart warning in {findings:?}"
    );
    assert!(
        findings
            .iter()
            .any(|f| f.kind == FindingKind::MonoUnsafePart && f.severity == Severity::Warning),
        "expected MonoUnsafePart warning in {findings:?}"
    );
    assert!(
        !findings.iter().any(|f| f.kind == FindingKind::BuriedPart),
        "a part soloing within 6 LU of the mix should not also be flagged as buried"
    );
}

#[test]
fn opening_four_bar_drum_only_intro_emits_harmony_dropout_warning() {
    let sections = [dummy_section("DJ Intro", 0, 8)];
    let parts = [
        dummy_part("kick", PartRole::Drums),
        dummy_part("chords", PartRole::Harmony),
    ];
    let part_bars_playing = [
        alloc::vec![true; 8],
        alloc::vec![false, false, false, false, true, true, true, true],
    ];
    let findings = run_derive(&sections, &parts, &part_bars_playing, &[]);
    assert!(
        findings.iter().any(|f| {
            f.kind == FindingKind::HarmonyDropout
                && f.severity == Severity::Warning
                && f.detail == "bars 1-4 play drums only with no bass, harmony or melody"
        }),
        "expected opening 4-bar drum-only HarmonyDropout warning in {findings:?}"
    );
}

#[test]
fn mid_section_and_post_intro_harmony_holes_emit_warnings_while_break_and_outro_do_not() {
    let sections = [
        dummy_section("DJ Intro", 0, 8),
        dummy_section("Groove", 8, 16),
        dummy_section("Lift", 16, 24),
        dummy_section("Dub Break", 24, 32),
        dummy_section("DJ Outro", 32, 40),
    ];
    let parts = [
        dummy_part("kick", PartRole::Drums),
        dummy_part("chords", PartRole::Harmony),
    ];
    let mut chord_bars = Vec::new();
    chord_bars.extend_from_slice(&[true; 8]);
    chord_bars.extend_from_slice(&[false, false, false, false, true, true, true, true]);
    chord_bars.extend_from_slice(&[true, true, true, true, true, true, false, false]);
    chord_bars.extend_from_slice(&[true, true, true, true, false, false, false, false]);
    chord_bars.extend_from_slice(&[true, true, true, true, false, false, false, false]);

    let part_bars_playing = [alloc::vec![true; 40], chord_bars];
    let findings = run_derive(&sections, &parts, &part_bars_playing, &[]);
    let dropouts: Vec<&Finding> = findings
        .iter()
        .filter(|f| f.kind == FindingKind::HarmonyDropout)
        .collect();
    assert_eq!(dropouts.len(), 2, "unexpected: {dropouts:?}");
    assert!(
        dropouts
            .iter()
            .any(|f| f.section.as_deref() == Some("Groove") && f.bars == (9, 12))
    );
    assert!(
        dropouts
            .iter()
            .any(|f| f.section.as_deref() == Some("Lift") && f.bars == (23, 24))
    );
}

#[test]
fn abrupt_filter_jumps_emit_warnings_while_smooth_continuous_ramps_do_not() {
    let sections = [dummy_section("Groove", 0, 8), dummy_section("Lift", 8, 16)];
    let jump_events = [
        filter_event("music_sweep", "cutoff", 6500.0, 20000.0, 0.0, 32.0),
        filter_event("music_sweep", "cutoff", 4200.0, 12000.0, 32.0, 64.0),
        filter_event("chords_filter", "cutoff", 1600.0, 600.0, 48.0, 48.1),
    ];
    let findings = run_derive(&sections, &[], &[], &jump_events);
    let jumps: Vec<&Finding> = findings
        .iter()
        .filter(|f| f.kind == FindingKind::AbruptFilterJump && f.severity == Severity::Warning)
        .collect();
    assert_eq!(jumps.len(), 2, "expected 2 jumps in {jumps:?}");
    assert!(
        jumps
            .iter()
            .any(|f| f.detail.contains("20000 Hz to 4200 Hz at bar 9"))
    );
    assert!(
        jumps
            .iter()
            .any(|f| f.detail.contains("1600 Hz to 600 Hz at bar 13"))
    );

    let smooth_events = [
        filter_event("chords_filter", "cutoff", 950.0, 1200.0, 0.0, 32.0),
        filter_event("chords_filter", "cutoff", 1200.0, 1400.0, 32.0, 64.0),
    ];
    let smooth = run_derive(&sections, &[], &[], &smooth_events);
    assert!(
        !smooth
            .iter()
            .any(|f| f.kind == FindingKind::AbruptFilterJump)
    );
}

#[test]
fn buried_lead_emits_warning_when_solo_is_far_under_mix_and_mute_drop_is_tiny() {
    use crate::analysis::listening::{
        markdown::format_listening_markdown,
        report::{BarSummary, ListeningReport},
    };

    const CHORUS_START_BAR: usize = 32;
    const CHORUS_END_BAR: usize = 40;
    const SECTION_MIX_LUFS: f64 = -10.0;
    const BURIED_SOLO_LUFS: f64 = -17.7;
    const BURIED_MUTE_DROP_LU: f64 = 0.6;
    const AUDIBLE_SOLO_LUFS: f64 = -14.5;
    const STRONG_MUTE_DROP_LU: f64 = 1.4;

    let mut chorus = dummy_section("chorus_1a", CHORUS_START_BAR, CHORUS_END_BAR);
    chorus.loudness_lufs = SECTION_MIX_LUFS;
    chorus.parts_playing = alloc::vec![
        "kick".into(),
        "lead_vox".into(),
        "healthy_lead".into(),
        "loud_drop_lead".into(),
        "quiet_pad".into(),
    ];
    chorus.levels = alloc::vec![
        PartLevel {
            part: "lead_vox".into(),
            role: PartRole::Melody,
            bars_playing: 8,
            band_ratio_db: alloc::vec![None; 10],
            main_band_hz: Some(2_000.0),
            main_ratio_db: Some(-1.5),
            loudness_share_lu: BURIED_MUTE_DROP_LU,
            audibility: Audibility::Clear,
            solo_lufs: Some(BURIED_SOLO_LUFS),
            solo_correlation: Some(0.92),
        },
        PartLevel {
            part: "healthy_lead".into(),
            role: PartRole::Melody,
            bars_playing: 8,
            band_ratio_db: alloc::vec![None; 10],
            main_band_hz: Some(2_000.0),
            main_ratio_db: Some(1.0),
            loudness_share_lu: BURIED_MUTE_DROP_LU,
            audibility: Audibility::Clear,
            solo_lufs: Some(AUDIBLE_SOLO_LUFS),
            solo_correlation: Some(0.90),
        },
        PartLevel {
            part: "loud_drop_lead".into(),
            role: PartRole::Melody,
            bars_playing: 8,
            band_ratio_db: alloc::vec![None; 10],
            main_band_hz: Some(2_000.0),
            main_ratio_db: Some(0.5),
            loudness_share_lu: STRONG_MUTE_DROP_LU,
            audibility: Audibility::Clear,
            solo_lufs: Some(BURIED_SOLO_LUFS),
            solo_correlation: Some(0.88),
        },
        PartLevel {
            part: "quiet_pad".into(),
            role: PartRole::Harmony,
            bars_playing: 8,
            band_ratio_db: alloc::vec![None; 10],
            main_band_hz: Some(500.0),
            main_ratio_db: Some(-2.0),
            loudness_share_lu: BURIED_MUTE_DROP_LU,
            audibility: Audibility::Clear,
            solo_lufs: Some(BURIED_SOLO_LUFS),
            solo_correlation: Some(0.85),
        },
    ];

    let part_summaries = alloc::vec![dummy_part("lead_vox", PartRole::Melody)];
    let findings = run_derive(&[chorus.clone()], &part_summaries, &[], &[]);
    let buried_leads: Vec<&Finding> = findings
        .iter()
        .filter(|f| f.kind == FindingKind::BuriedLead)
        .collect();
    assert_eq!(
        buried_leads.len(),
        1,
        "Expected exactly one buried lead finding (only lead_vox), got: {findings:?}"
    );
    let finding = buried_leads[0];
    assert_eq!(finding.severity, Severity::Warning);
    assert_eq!(finding.section.as_deref(), Some("chorus_1a"));
    assert_eq!(finding.bars, (33, 40));
    assert_eq!(finding.parts, alloc::vec![String::from("lead_vox")]);
    assert!(
        finding
            .detail
            .contains("lead_vox adds only +0.6 LU and sits 7.7 LU under the mix"),
        "Unexpected detail wording: {}",
        finding.detail
    );
    assert!(!finding.advice.is_empty(), "Expected concrete Try: advice");

    let report = ListeningReport {
        bpm: 167.0,
        first_bar: CHORUS_START_BAR,
        end_bar: CHORUS_END_BAR,
        duration_secs: 11.5,
        loudness_lufs: SECTION_MIX_LUFS,
        sections: alloc::vec![chorus],
        bars: (CHORUS_START_BAR..CHORUS_END_BAR)
            .map(|bar| BarSummary {
                bar,
                loudness_lufs: SECTION_MIX_LUFS,
                stereo_width: 0.45,
                parts_playing: 5,
                roughness: None,
            })
            .collect(),
        parts: part_summaries,
        part_bar_levels: Vec::new(),
        part_bars_playing: Vec::new(),
        clashes: Vec::new(),
        static_stretches: Vec::new(),
        repeated_sections: Vec::new(),
        findings,
    };
    let md = format_listening_markdown(&report, "buried_lead_test", &[]);
    assert!(
        md.contains(
            "**warning · buried lead** · chorus_1a (bars 33-40): lead_vox adds only +0.6 LU and sits 7.7 LU under the mix. *Try:*"
        ),
        "Markdown missing expected buried-lead line:\n{md}"
    );
    assert!(md.contains("## Arc"), "Arc table must still render:\n{md}");
    assert!(
        md.contains("| part | role | bars | main band Hz | vs rest dB | heard as | mute drop LU | solo LUFS | solo corr |"),
        "Section balance table must still render:\n{md}"
    );
    assert!(
        md.contains("## Parts"),
        "Parts summary table must still render:\n{md}"
    );
}

#[test]
fn backing_melody_layers_under_a_carrying_lead_are_notices_not_warnings() {
    const SECTION_MIX_LUFS: f64 = -10.5;
    const LEAD_SOLO_LUFS: f64 = -12.0;
    const LEAD_MUTE_DROP_LU: f64 = 2.2;
    const BACKING_SOLO_LUFS: f64 = -18.0;
    const BACKING_MUTE_DROP_LU: f64 = 0.3;

    let melody = |part: &str, share: f64, solo: f64| PartLevel {
        part: part.into(),
        role: PartRole::Melody,
        bars_playing: 8,
        band_ratio_db: alloc::vec![None; 10],
        main_band_hz: Some(1_000.0),
        main_ratio_db: Some(-3.0),
        loudness_share_lu: share,
        audibility: Audibility::Clear,
        solo_lufs: Some(solo),
        solo_correlation: Some(0.95),
    };
    let mut chorus = dummy_section("chorus_1a", 32, 40);
    chorus.loudness_lufs = SECTION_MIX_LUFS;
    chorus.parts_playing = alloc::vec!["lead_vox".into(), "male_vox".into(), "synth_lead".into()];
    chorus.levels = alloc::vec![
        melody("lead_vox", LEAD_MUTE_DROP_LU, LEAD_SOLO_LUFS),
        melody("male_vox", BACKING_MUTE_DROP_LU, BACKING_SOLO_LUFS),
        melody("synth_lead", BACKING_MUTE_DROP_LU, BACKING_SOLO_LUFS),
    ];

    let findings = run_derive(&[chorus], &[], &[], &[]);
    let buried_leads: Vec<&Finding> = findings
        .iter()
        .filter(|f| f.kind == FindingKind::BuriedLead)
        .collect();
    assert_eq!(
        buried_leads.len(),
        2,
        "both backing layers are reported: {buried_leads:?}"
    );
    for finding in buried_leads {
        assert_eq!(
            finding.severity,
            Severity::Notice,
            "a backing layer under an audible lead is a notice, not a warning: {finding:?}"
        );
        assert!(
            finding
                .detail
                .ends_with("while lead_vox carries the melody"),
            "the notice names the carrying part: {}",
            finding.detail
        );
    }
}

#[test]
fn primary_or_severe_tonal_defects_escalate_to_warnings_while_mild_secondary_stay_notices() {
    use crate::analysis::listening::report::SectionTone;

    const DROP_LUFS: f64 = -10.0;
    const VERSE_LUFS: f64 = -14.0;
    const BREAK_LUFS: f64 = -16.0;
    const MILD_DULL_SLOPE: f64 = -4.1;
    const SEVERE_DULL_SLOPE: f64 = -5.2;
    const HEALTHY_AIR_DB: f64 = -14.0;
    const SEVERE_AIR_DEFICIT_DB: f64 = -25.0;

    let mut drop = dummy_section("drop", 0, 8);
    drop.loudness_lufs = DROP_LUFS;
    drop.tone = Some(SectionTone {
        band_rel_db: alloc::vec![],
        hf_slope_db_per_oct: MILD_DULL_SLOPE,
        low_mid_excess_db: 0.0,
        air_rel_db: HEALTHY_AIR_DB,
    });

    let mut verse = dummy_section("verse", 8, 16);
    verse.loudness_lufs = VERSE_LUFS;
    verse.tone = Some(SectionTone {
        band_rel_db: alloc::vec![],
        hf_slope_db_per_oct: MILD_DULL_SLOPE,
        low_mid_excess_db: 0.0,
        air_rel_db: HEALTHY_AIR_DB,
    });

    let mut breakdown = dummy_section("breakdown", 16, 24);
    breakdown.loudness_lufs = BREAK_LUFS;
    breakdown.tone = Some(SectionTone {
        band_rel_db: alloc::vec![],
        hf_slope_db_per_oct: SEVERE_DULL_SLOPE,
        low_mid_excess_db: 0.0,
        air_rel_db: SEVERE_AIR_DEFICIT_DB,
    });

    let findings = run_derive(&[drop, verse, breakdown], &[], &[], &[]);
    let dull: Vec<&Finding> = findings
        .iter()
        .filter(|f| f.kind == FindingKind::Dull)
        .collect();
    assert_eq!(dull.len(), 3, "expected 3 dull findings in {dull:?}");
    let sev_for = |sec: &str, kind: FindingKind| {
        findings
            .iter()
            .find(|f| f.section.as_deref() == Some(sec) && f.kind == kind)
            .map(|f| f.severity)
    };
    assert_eq!(
        sev_for("drop", FindingKind::Dull),
        Some(Severity::Warning),
        "primary loudest section dullness must escalate to Warning"
    );
    assert_eq!(
        sev_for("verse", FindingKind::Dull),
        Some(Severity::Notice),
        "mild secondary section dullness must remain Notice"
    );
    assert_eq!(
        sev_for("breakdown", FindingKind::Dull),
        Some(Severity::Warning),
        "severe slope deficit must escalate to Warning even in a quiet section"
    );
    assert_eq!(
        sev_for("breakdown", FindingKind::NoAir),
        Some(Severity::Warning),
        "severe 16 kHz air deficit must escalate to Warning"
    );
}
