//! Adversarial QA tests (`ML.74-D1`) for the `--listen` `buried lead` warning
//! (`crates/tonalang/src/analysis/listening/findings/mod.rs` and `session.rs`).

use tonalang::analysis::listening::{
    arrangement::SectionSpan,
    balance::{Audibility, PartLevel},
    findings::{
        BURIED_LEAD_MAX_MUTE_DROP_LU, BURIED_LEAD_MIN_UNDER_MIX_LU, Finding, FindingInputs,
        FindingKind, Severity, derive_findings,
    },
    meter::SILENCE_DB,
    notes::PartRole,
    report::SectionProfile,
};

const SECTION_LOUDNESS_LUFS: f64 = -11.0;
const HEALTHY_CORRELATION: f64 = 0.92;
const MAIN_MELODY_BAND_HZ: f32 = 2_000.0;
const BAND_SLOT_COUNT: usize = 10;
const SECTION_BAR_COUNT: usize = 8;
const THRESHOLD_EPSILON_LU: f64 = 1e-4;
const DEEP_UNDER_MIX_LU: f64 = 10.0;
const TINY_MUTE_DROP_LU: f64 = 0.15;
const NEGATIVE_PHASE_CANCEL_DROP_LU: f64 = -0.20;

fn make_section(levels: Vec<PartLevel>) -> SectionProfile {
    let parts_playing: Vec<String> = levels.iter().map(|l| l.part.clone()).collect();
    SectionProfile {
        span: SectionSpan {
            name: String::from("chorus"),
            start_bar: 0,
            end_bar: SECTION_BAR_COUNT,
        },
        start_secs: 0.0,
        loudness_lufs: SECTION_LOUDNESS_LUFS,
        loudness_change_lu: None,
        stereo_width: 0.45,
        crest_db: Some(9.5),
        tone: None,
        parts_playing,
        onsets_per_bar: 8.0,
        roughness: None,
        key: None,
        levels,
        part_dynamics: Vec::new(),
    }
}

fn make_part_level(
    name: &str,
    role: PartRole,
    solo_lufs: Option<f64>,
    mute_drop_lu: f64,
    audibility: Audibility,
) -> PartLevel {
    PartLevel {
        part: String::from(name),
        role,
        bars_playing: SECTION_BAR_COUNT,
        band_ratio_db: vec![None; BAND_SLOT_COUNT],
        main_band_hz: Some(MAIN_MELODY_BAND_HZ),
        main_ratio_db: Some(-8.0),
        loudness_share_lu: mute_drop_lu,
        audibility,
        solo_lufs,
        solo_correlation: Some(HEALTHY_CORRELATION),
    }
}

fn derive_section_findings(section: SectionProfile) -> Vec<Finding> {
    let sections = [section];
    derive_findings(&FindingInputs {
        sections: &sections,
        parts: &[],
        part_bars_playing: &[],
        events: &[],
        first_bar: 0,
        clashes: &[],
        bar_roughness: &[],
        static_stretches: &[],
        repeated_sections: &[],
    })
}

#[test]
fn buried_lead_exact_threshold_boundaries() {
    let exact_solo_at_6lu = SECTION_LOUDNESS_LUFS - BURIED_LEAD_MIN_UNDER_MIX_LU;
    let just_under_1lu_drop = BURIED_LEAD_MAX_MUTE_DROP_LU - THRESHOLD_EPSILON_LU;

    // 1. Exactly 6.0 LU under mix and 0.9999 LU (< 1.0 LU) mute drop -> MUST flag BuriedLead,
    //    and must not double-emit BuriedPart or MaskedMelody for the same part.
    let flagged = derive_section_findings(make_section(vec![make_part_level(
        "lead_exact",
        PartRole::Melody,
        Some(exact_solo_at_6lu),
        just_under_1lu_drop,
        Audibility::Buried,
    )]));
    assert_eq!(
        flagged
            .iter()
            .filter(|f| f.kind == FindingKind::BuriedLead && f.severity == Severity::Warning)
            .count(),
        1,
        "Expected BuriedLead at exact 6.0 LU under mix & 0.9999 LU mute drop, got: {flagged:?}"
    );
    assert!(
        !flagged
            .iter()
            .any(|f| matches!(f.kind, FindingKind::BuriedPart | FindingKind::MaskedMelody)),
        "BuriedLead must short-circuit duplicate BuriedPart/MaskedMelody findings: {flagged:?}"
    );

    // 2. 5.9999 LU under mix (< 6.0 LU) -> MUST NOT flag BuriedLead.
    let not_under_enough = derive_section_findings(make_section(vec![make_part_level(
        "lead_5_9999",
        PartRole::Melody,
        Some(exact_solo_at_6lu + THRESHOLD_EPSILON_LU),
        TINY_MUTE_DROP_LU,
        Audibility::Clear,
    )]));
    assert!(
        !not_under_enough
            .iter()
            .any(|f| f.kind == FindingKind::BuriedLead),
        "5.9999 LU under mix must not trigger BuriedLead: {not_under_enough:?}"
    );

    // 3. 10.0 LU under mix, but mute drop == 1.0 LU exactly -> MUST NOT flag BuriedLead.
    let drop_at_one = derive_section_findings(make_section(vec![make_part_level(
        "lead_drop_1_0",
        PartRole::Melody,
        Some(SECTION_LOUDNESS_LUFS - DEEP_UNDER_MIX_LU),
        BURIED_LEAD_MAX_MUTE_DROP_LU,
        Audibility::Clear,
    )]));
    assert!(
        !drop_at_one
            .iter()
            .any(|f| f.kind == FindingKind::BuriedLead),
        "Mute drop == 1.0 LU must not trigger BuriedLead (< 1.0 LU required): {drop_at_one:?}"
    );

    // 4. Negative mute drop (-0.20 LU from phase cancellation) + >= 6.0 LU under mix -> MUST flag.
    let phase_cancel = derive_section_findings(make_section(vec![make_part_level(
        "lead_phase_cancel",
        PartRole::Melody,
        Some(exact_solo_at_6lu),
        NEGATIVE_PHASE_CANCEL_DROP_LU,
        Audibility::Blended,
    )]));
    assert!(
        phase_cancel
            .iter()
            .any(|f| f.kind == FindingKind::BuriedLead && f.parts == ["lead_phase_cancel"]),
        "Negative mute drop with 6.0 LU under mix must trigger BuriedLead: {phase_cancel:?}"
    );
}

#[test]
fn buried_lead_never_flags_non_melody_roles() {
    let non_melody_levels = vec![
        make_part_level(
            "kick",
            PartRole::Drums,
            Some(SECTION_LOUDNESS_LUFS - DEEP_UNDER_MIX_LU),
            TINY_MUTE_DROP_LU,
            Audibility::Clear,
        ),
        make_part_level(
            "sub_bass",
            PartRole::Bass,
            Some(SECTION_LOUDNESS_LUFS - DEEP_UNDER_MIX_LU),
            TINY_MUTE_DROP_LU,
            Audibility::Clear,
        ),
        make_part_level(
            "warm_pad",
            PartRole::Harmony,
            Some(SECTION_LOUDNESS_LUFS - DEEP_UNDER_MIX_LU),
            TINY_MUTE_DROP_LU,
            Audibility::Clear,
        ),
        make_part_level(
            "riser_fx",
            PartRole::Effects,
            Some(SECTION_LOUDNESS_LUFS - DEEP_UNDER_MIX_LU),
            TINY_MUTE_DROP_LU,
            Audibility::Clear,
        ),
    ];
    let findings = derive_section_findings(make_section(non_melody_levels));
    assert!(
        !findings.iter().any(|f| f.kind == FindingKind::BuriedLead),
        "Non-melody roles must never emit BuriedLead, got: {findings:?}"
    );
}

#[test]
fn buried_lead_flags_multiple_buried_melody_parts_independently() {
    let levels = vec![
        make_part_level(
            "lead_vox",
            PartRole::Melody,
            Some(SECTION_LOUDNESS_LUFS - 8.5),
            0.35,
            Audibility::Blended,
        ),
        make_part_level(
            "counter_lead",
            PartRole::Melody,
            Some(SECTION_LOUDNESS_LUFS - 6.4),
            0.80,
            Audibility::Clear,
        ),
        make_part_level(
            "main_hook",
            PartRole::Melody,
            Some(SECTION_LOUDNESS_LUFS - 3.2),
            2.10,
            Audibility::Leading,
        ),
    ];
    let findings = derive_section_findings(make_section(levels));
    let buried_parts: Vec<&str> = findings
        .iter()
        .filter(|f| f.kind == FindingKind::BuriedLead)
        .flat_map(|f| f.parts.iter().map(String::as_str))
        .collect();
    assert_eq!(
        buried_parts,
        vec!["lead_vox", "counter_lead"],
        "Each buried melody part must emit its own BuriedLead finding while sparing healthy leads: {findings:?}"
    );
}

#[test]
fn buried_lead_flags_zero_gain_inaudible_melody_lead_with_scheduled_notes() {
    // A melody lead with scheduled notes in the section (`bars_playing == 8`) whose gain was set
    // to 0.0 (or -70 dB, so solo_lufs == SILENCE_DB and mute_drop == 0.0 LU) is completely buried
    // beneath the -11 LUFS mix and must emit `BuriedLead`.
    let levels = vec![make_part_level(
        "muted_lead_vox",
        PartRole::Melody,
        Some(SILENCE_DB),
        0.0,
        Audibility::Inaudible,
    )];
    let findings = derive_section_findings(make_section(levels));
    assert!(
        findings
            .iter()
            .any(|f| f.kind == FindingKind::BuriedLead && f.parts == ["muted_lead_vox"]),
        "Zero-gain / silent melody lead with scheduled notes in active mix should emit BuriedLead, got: {findings:?}"
    );
}

#[cfg(feature = "native-codecs")]
#[test]
fn listening_session_detects_buried_lead_in_verse_even_when_chorus_mix_is_louder() {
    use tonalang::{
        analysis::listening::session::{ListenRequest, run_listening_session},
        compile,
    };

    const LISTEN_SAMPLE_RATE_HZ: f32 = 44_100.0;

    let script = "\
bpm: 128
mastering: #raw
automix: false
kick = Drum(#kick, gain: 0.9)
pad = Saw(voices: 4, cutoff: 1800hz, gain: 0.55)
lead = Voice(voice: #nova, model: #formant, gain: 1.5)

#verse 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    pad [Cm:1bar  Ab:1bar]
    lead [C4@0.15:4 Eb4@0.15:4 G4@0.15:4 C5@0.15:4 | Bb4@0.15:4 G4@0.15:4 Eb4@0.15:4 C4@0.15:4]
        \"\"\"
        whis-per in rain
        lost in the mix
        \"\"\"
}

#chorus 2bars {
    kick [X _ x _  X _ x _  X _ x _  X _ x _]
    pad [Cm:1bar  Ab:1bar]
    lead [G4@1.0:4 C5@1.0:4 Eb5@1.0:4 D5@1.0:4 | C5@1.0:4 Bb4@1.0:4 G4@1.0:4 C5@1.0:4]
        \"\"\"
        sing-ing out loud
        clear at the top
        \"\"\"
}
";
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.is_empty(),
        "Expected 0 diagnostics, got: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled multi-section graph");
    let out_dir = tempfile::tempdir().expect("temp dir for listening report");
    let outcome = run_listening_session(&ListenRequest {
        graph: &graph,
        title: "ml74_multi_section_buried_lead",
        sample_rate: LISTEN_SAMPLE_RATE_HZ,
        window: None,
        out_dir: out_dir.path(),
    })
    .expect("run_listening_session must succeed");

    let verse_buried = outcome.report.findings.iter().any(|f| {
        f.kind == FindingKind::BuriedLead
            && f.section.as_deref() == Some("verse")
            && f.parts.iter().any(|p| p == "lead")
    });
    assert!(
        verse_buried,
        "Expected `--listen` to flag buried `lead` in `#verse` even when `#chorus` is louder; sections={:#?}, findings={:#?}",
        outcome.report.sections, outcome.report.findings
    );
}
